package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"time"

	"github.com/libp2p/go-libp2p/core/host"
	"github.com/libp2p/go-libp2p/core/network"
	"github.com/libp2p/go-libp2p/core/peer"
	"github.com/libp2p/go-libp2p/core/peerstore"
	"github.com/libp2p/go-libp2p/core/protocol"
)

const (
	tunnelProtocol    protocol.ID = "/tcp-tunnel/1.0.0"
	dialTimeout                   = 15 * time.Second
	targetTimeout                 = 5 * time.Second
	statusOK                      = 0
	statusUnavailable             = 1
)

func serveTarget(ctx context.Context, node host.Host, visitors peerSet, target string) {
	node.SetStreamHandler(tunnelProtocol, func(stream network.Stream) {
		if !visitors.has(stream.Conn().RemotePeer()) {
			_ = stream.Reset()
			return
		}
		dialer := net.Dialer{Timeout: targetTimeout}
		conn, err := dialer.DialContext(ctx, "tcp", target)
		_ = stream.SetWriteDeadline(time.Now().Add(targetTimeout))
		if err != nil {
			if _, writeErr := stream.Write([]byte{statusUnavailable}); writeErr != nil {
				_ = stream.Reset()
			} else {
				_ = stream.Close()
			}
			log.Printf("target connection failed: %v", err)
			return
		}
		tcp := conn.(*net.TCPConn)
		defer tcp.Close()
		if _, err := stream.Write([]byte{statusOK}); err != nil {
			_ = stream.Reset()
			return
		}
		_ = stream.SetWriteDeadline(time.Time{})
		bridge(tcp, stream)
	})
}

func forward(ctx context.Context, node host.Host, target peer.AddrInfo, listener *net.TCPListener) error {
	node.Peerstore().AddAddrs(target.ID, target.Addrs, peerstore.PermanentAddrTTL)
	// Establish a session while the local application is starting, so the first
	// request need not also wait for relay setup and the direct connection attempt.
	go func() {
		dialCtx, cancel := context.WithTimeout(network.WithAllowLimitedConn(ctx, "warm up tunnel"), dialTimeout)
		defer cancel()
		if err := node.Connect(dialCtx, target); err != nil && ctx.Err() == nil {
			log.Printf("initial connection not ready: %v", err)
		}
	}()
	stop := context.AfterFunc(ctx, func() { _ = listener.Close() })
	defer stop()
	for {
		tcp, err := listener.AcceptTCP()
		if err != nil {
			if ctx.Err() != nil {
				return nil
			}
			return err
		}
		go func() {
			defer tcp.Close()
			if err := forwardConnection(ctx, node, target.ID, tcp); err != nil && ctx.Err() == nil {
				log.Printf("forward failed: %v", err)
			}
		}()
	}
}

func forwardConnection(ctx context.Context, node host.Host, target peer.ID, tcp *net.TCPConn) error {
	dialCtx, cancel := context.WithTimeout(network.WithAllowLimitedConn(ctx, "open TCP tunnel"), dialTimeout)
	stream, err := node.NewStream(dialCtx, target, tunnelProtocol)
	cancel()
	if err != nil {
		return fmt.Errorf("open stream: %w", err)
	}
	var status [1]byte
	_ = stream.SetReadDeadline(time.Now().Add(2 * targetTimeout))
	if _, err := io.ReadFull(stream, status[:]); err != nil {
		_ = stream.Reset()
		return fmt.Errorf("read destination status: %w", err)
	}
	if status[0] != statusOK {
		_ = stream.Close()
		return errors.New("server could not reach its configured TCP destination")
	}
	_ = stream.SetReadDeadline(time.Time{})
	path := "direct"
	if isCircuit(stream.Conn().RemoteMultiaddr()) {
		path = "relay"
	}
	log.Printf("path=%s transport=%s", path, stream.Conn().ConnState().Transport)
	bridge(tcp, stream)
	return nil
}

type halfWriter interface {
	io.Writer
	CloseWrite() error
}

func bridge(tcp *net.TCPConn, stream network.Stream) {
	results := make(chan error, 2)
	copyDirection := func(dst halfWriter, src io.Reader) {
		_, err := io.Copy(dst, src)
		if err == nil {
			err = dst.CloseWrite()
		}
		results <- err
	}
	go copyDirection(tcp, stream)
	go copyDirection(stream, tcp)
	failed := false
	for range 2 {
		if err := <-results; err != nil && !failed {
			_ = stream.Reset()
			_ = tcp.Close()
			failed = true
		}
	}
	if !failed {
		_ = stream.Close()
	}
}
