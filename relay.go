package main

import (
	"context"
	"flag"
	"log"
	"slices"
	"strings"
	"time"

	libp2p "github.com/libp2p/go-libp2p"
	"github.com/libp2p/go-libp2p/core/control"
	"github.com/libp2p/go-libp2p/core/host"
	"github.com/libp2p/go-libp2p/core/network"
	"github.com/libp2p/go-libp2p/core/peer"
	circuit "github.com/libp2p/go-libp2p/p2p/protocol/circuitv2/client"
	"github.com/libp2p/go-libp2p/p2p/protocol/circuitv2/relay"
	"github.com/libp2p/go-libp2p/p2p/protocol/holepunch"
	ma "github.com/multiformats/go-multiaddr"
)

const relayRetryInterval = 10 * time.Second

type peerSet map[peer.ID]struct{}

func (p peerSet) has(id peer.ID) bool {
	_, ok := p[id]
	return ok
}

func (p peerSet) AllowReserve(id peer.ID, _ ma.Multiaddr) bool {
	return p.has(id)
}

func (p peerSet) AllowConnect(src peer.ID, _ ma.Multiaddr, dst peer.ID) bool {
	return p.has(src) && p.has(dst)
}

func runRelay(ctx context.Context, args []string) error {
	flags := flag.NewFlagSet("relay", flag.ContinueOnError)
	keyPath := flags.String("key", "", "relay identity file")
	allowed := flags.String("allow", "", "comma-separated peer IDs permitted to use this relay")
	listen := flags.String("listen", "/ip4/0.0.0.0/udp/4001/quic-v1,/ip4/0.0.0.0/tcp/4001",
		"comma-separated listen multiaddrs")
	if err := parseFlags(flags, args); err != nil {
		return err
	}
	peers, err := parsePeers(*allowed)
	if err != nil {
		return err
	}
	key, err := readIdentity(*keyPath)
	if err != nil {
		return err
	}
	node, err := libp2p.New(libp2p.Identity(key), libp2p.DisableMetrics(),
		libp2p.ListenAddrStrings(strings.Split(*listen, ",")...))
	if err != nil {
		return err
	}
	defer node.Close()
	service, err := startRelay(node, peers)
	if err != nil {
		return err
	}
	defer service.Close()
	log.Printf("relay peer=%s", node.ID())
	printAddresses(node)
	<-ctx.Done()
	return nil
}

func startRelay(node host.Host, peers peerSet) (*relay.Relay, error) {
	resources := relay.DefaultResources()
	resources.BufferSize = 32 * 1024
	// The relay is private. Keep its circuit count limits, while allowing
	// long-lived connections and transfers greater than the library's 128 KiB default.
	resources.Limit = nil
	return relay.New(node, relay.WithResources(resources), relay.WithACL(peers))
}

func maintainReservation(ctx context.Context, node host.Host, relay peer.AddrInfo) {
	ticker := time.NewTicker(relayRetryInterval)
	defer ticker.Stop()
	var renewAt time.Time
	for {
		connected := node.Network().Connectedness(relay.ID) == network.Connected
		if !connected || time.Now().After(renewAt) {
			attempt, cancel := context.WithTimeout(ctx, dialTimeout)
			reservation, err := circuit.Reserve(attempt, node, relay)
			cancel()
			if err != nil && ctx.Err() == nil {
				log.Printf("relay reservation failed, will retry: %v", err)
			}
			if err == nil {
				if renewAt.IsZero() || !connected {
					log.Printf("relay reservation ready: relay=%s", relay.ID)
				}
				renewAt = reservation.Expiration.Add(-time.Minute)
			} else {
				renewAt = time.Time{}
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}

func prepareHolePunch(ctx context.Context, node host.Host, relay peer.AddrInfo) {
	ctx, cancel := context.WithTimeout(ctx, 3*time.Second)
	defer cancel()
	// Learn an observed public address from the relay before opening the circuit.
	// Otherwise the server can ask to punch before the visitor supports DCUtR.
	if err := node.Connect(ctx, relay); err != nil {
		return
	}
	ticker := time.NewTicker(50 * time.Millisecond)
	defer ticker.Stop()
	for !slices.Contains(node.Mux().Protocols(), holepunch.Protocol) {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}

type relayOnly struct{ target peer.ID }

func (g relayOnly) InterceptPeerDial(peer.ID) bool              { return true }
func (g relayOnly) InterceptAccept(network.ConnMultiaddrs) bool { return true }
func (g relayOnly) InterceptAddrDial(id peer.ID, addr ma.Multiaddr) bool {
	return id != g.target || isCircuit(addr)
}
func (g relayOnly) InterceptSecured(_ network.Direction, id peer.ID, conn network.ConnMultiaddrs) bool {
	return id != g.target || isCircuit(conn.RemoteMultiaddr())
}
func (g relayOnly) InterceptUpgraded(conn network.Conn) (bool, control.DisconnectReason) {
	return conn.RemotePeer() != g.target || isCircuit(conn.RemoteMultiaddr()), 0
}

func isCircuit(addr ma.Multiaddr) bool {
	_, err := addr.ValueForProtocol(ma.P_CIRCUIT)
	return err == nil
}
