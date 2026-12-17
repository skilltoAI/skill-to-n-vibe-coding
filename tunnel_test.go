package main

import (
	"bytes"
	"context"
	"io"
	"net"
	"testing"
	"time"

	libp2p "github.com/libp2p/go-libp2p"
	"github.com/libp2p/go-libp2p/core/host"
	"github.com/libp2p/go-libp2p/core/peer"
	circuit "github.com/libp2p/go-libp2p/p2p/protocol/circuitv2/client"
)

func TestForward(t *testing.T) {
	for _, mode := range []string{"direct", "relay"} {
		t.Run(mode, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(t.Context(), 25*time.Second)
			defer cancel()
			server := testPeer(t)
			options := []libp2p.Option(nil)
			if mode == "relay" {
				options = append(options, libp2p.ConnectionGater(relayOnly{target: server.ID()}))
			}
			visitor := testPeer(t, options...)
			backend := testListener(t)
			serveTarget(ctx, server, peerSet{visitor.ID(): {}}, backend.Addr().String())
			backendResult := make(chan error, 1)
			go func() {
				conn, err := backend.AcceptTCP()
				if err == nil {
					defer conn.Close()
					_ = conn.SetDeadline(time.Now().Add(20 * time.Second))
					// The destination replies only after the client half-closes.
					var body []byte
					body, err = io.ReadAll(conn)
					if err == nil {
						_, err = io.Copy(conn, bytes.NewReader(body))
					}
				}
				backendResult <- err
			}()

			target := peer.AddrInfo{ID: server.ID(), Addrs: server.Addrs()}
			if mode == "relay" {
				relay := testPeer(t)
				service, err := startRelay(relay, peerSet{server.ID(): {}, visitor.ID(): {}})
				if err != nil {
					t.Fatal(err)
				}
				t.Cleanup(func() { _ = service.Close() })
				relayInfo := peer.AddrInfo{ID: relay.ID(), Addrs: relay.Addrs()}
				if _, err := circuit.Reserve(ctx, server, relayInfo); err != nil {
					t.Fatal(err)
				}
				target, err = destination(server.ID().String(), "", &relayInfo)
				if err != nil {
					t.Fatal(err)
				}
				// A known direct address must not override forced relay mode.
				target.Addrs = append(target.Addrs, server.Addrs()...)
			}
			listener := testListener(t)
			go func() { _ = forward(ctx, visitor, target, listener) }()
			conn, err := net.DialTCP("tcp4", nil, listener.Addr().(*net.TCPAddr))
			if err != nil {
				t.Fatal(err)
			}
			defer conn.Close()
			_ = conn.SetDeadline(time.Now().Add(20 * time.Second))
			payload := bytes.Repeat([]byte("residential TCP forwarding\n"), 120_000)
			if _, err := io.Copy(conn, bytes.NewReader(payload)); err != nil {
				t.Fatal(err)
			}
			if err := conn.CloseWrite(); err != nil {
				t.Fatal(err)
			}
			reply, err := io.ReadAll(conn)
			if err != nil || !bytes.Equal(reply, payload) {
				t.Fatalf("got %d of %d bytes: %v", len(reply), len(payload), err)
			}
			if err := <-backendResult; err != nil {
				t.Fatal(err)
			}
			conns := visitor.Network().ConnsToPeer(server.ID())
			if len(conns) == 0 {
				t.Fatal("peer connection missing")
			}
			for _, link := range conns {
				if isCircuit(link.RemoteMultiaddr()) != (mode == "relay") {
					t.Fatalf("unexpected %s path: %s", mode, link.RemoteMultiaddr())
				}
			}
		})
	}
}

func testPeer(t *testing.T, options ...libp2p.Option) host.Host {
	t.Helper()
	base := []libp2p.Option{libp2p.DisableMetrics(),
		libp2p.ListenAddrStrings("/ip4/127.0.0.1/udp/0/quic-v1")}
	node, err := libp2p.New(append(base, options...)...)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = node.Close() })
	return node
}

func testListener(t *testing.T) *net.TCPListener {
	t.Helper()
	listener, err := net.ListenTCP("tcp4", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = listener.Close() })
	return listener
}
