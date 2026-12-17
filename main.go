package main

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"log"
	"net"
	"os"
	"os/signal"
	"strings"
	"syscall"

	libp2p "github.com/libp2p/go-libp2p"
	"github.com/libp2p/go-libp2p/core/crypto"
	"github.com/libp2p/go-libp2p/core/host"
	"github.com/libp2p/go-libp2p/core/peer"
	ma "github.com/multiformats/go-multiaddr"
)

func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	if err := run(ctx, os.Args[1:]); err != nil && !errors.Is(err, flag.ErrHelp) {
		log.Print(err)
		os.Exit(1)
	}
}

func run(ctx context.Context, args []string) error {
	fmtUsage := func() { fmt.Fprintln(os.Stderr, "Usage: tcp-tunnel <id|relay|serve|forward> [flags]") }
	if len(args) == 0 || args[0] == "-h" || args[0] == "--help" {
		fmtUsage()
		return nil
	}
	switch args[0] {
	case "id":
		flags := flag.NewFlagSet("id", flag.ContinueOnError)
		keyPath := flags.String("key", "", "private key file to create or read")
		if err := parseFlags(flags, args[1:]); err != nil {
			return err
		}
		key, err := initIdentity(*keyPath)
		if err != nil {
			return err
		}
		id, err := peer.IDFromPrivateKey(key)
		if err != nil {
			return err
		}
		fmt.Println(id)
	case "relay":
		return runRelay(ctx, args[1:])
	case "serve":
		return runServe(ctx, args[1:])
	case "forward":
		return runForward(ctx, args[1:])
	default:
		fmtUsage()
		return fmt.Errorf("unknown command %q", args[0])
	}
	return nil
}

func parseFlags(flags *flag.FlagSet, args []string) error {
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() != 0 {
		return fmt.Errorf("unexpected argument %q", flags.Arg(0))
	}
	return nil
}

func readIdentity(path string) (crypto.PrivKey, error) {
	if path == "" {
		return nil, errors.New("--key is required")
	}
	blob, err := os.ReadFile(path)
	if err != nil {
		return nil, fmt.Errorf("read identity (create it with tcp-tunnel id): %w", err)
	}
	return crypto.UnmarshalPrivateKey(blob)
}

func initIdentity(path string) (crypto.PrivKey, error) {
	if path == "" {
		return nil, errors.New("--key is required")
	}
	if _, err := os.Stat(path); !errors.Is(err, os.ErrNotExist) {
		return readIdentity(path)
	}
	key, _, err := crypto.GenerateEd25519Key(nil)
	if err != nil {
		return nil, err
	}
	blob, err := crypto.MarshalPrivateKey(key)
	if err != nil {
		return nil, err
	}
	file, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return nil, fmt.Errorf("create identity: %w", err)
	}
	_, writeErr := file.Write(blob)
	if err := errors.Join(writeErr, file.Close()); err != nil {
		return nil, errors.Join(err, os.Remove(path))
	}
	return key, nil
}

func runServe(ctx context.Context, args []string) error {
	flags := flag.NewFlagSet("serve", flag.ContinueOnError)
	keyPath := flags.String("key", "", "server identity file")
	relayAddress := flags.String("relay", "", "public relay multiaddr ending in /p2p/<peer-id>")
	allowed := flags.String("allow", "", "comma-separated visitor peer IDs allowed to connect")
	target := flags.String("target", "", "fixed destination TCP address, e.g. 127.0.0.1:8080")
	if err := parseFlags(flags, args); err != nil {
		return err
	}
	if hostname, port, err := net.SplitHostPort(*target); err != nil || hostname == "" || port == "" || port == "0" {
		return errors.New("--target must be a destination in host:port form")
	}
	visitors, err := parsePeers(*allowed)
	if err != nil {
		return err
	}
	relay, err := parseRelay(*relayAddress)
	if err != nil {
		return err
	}
	node, err := startPeer(*keyPath, libp2p.EnableHolePunching())
	if err != nil {
		return err
	}
	defer node.Close()
	serveTarget(ctx, node, visitors, *target)
	log.Printf("peer=%s target=%s", node.ID(), *target)
	if relay == nil {
		printAddresses(node)
	} else {
		go maintainReservation(ctx, node, *relay)
	}
	<-ctx.Done()
	return nil
}

func runForward(ctx context.Context, args []string) error {
	flags := flag.NewFlagSet("forward", flag.ContinueOnError)
	keyPath := flags.String("key", "", "visitor identity file")
	relayAddress := flags.String("relay", "", "public relay multiaddr ending in /p2p/<peer-id>")
	serverID := flags.String("peer", "", "server peer ID")
	direct := flags.String("direct", "", "optional reachable server multiaddr ending in /p2p/<peer-id>")
	path := flags.String("path", "auto", "auto or relay")
	listen := flags.String("listen", "127.0.0.1:18080", "local loopback TCP listener")
	if err := parseFlags(flags, args); err != nil {
		return err
	}
	if *path != "auto" && *path != "relay" {
		return errors.New("--path must be auto or relay")
	}
	if *path == "relay" && (*relayAddress == "" || *direct != "") {
		return errors.New("--path relay requires --relay and cannot be used with --direct")
	}
	relay, err := parseRelay(*relayAddress)
	if err != nil {
		return err
	}
	target, err := destination(*serverID, *direct, relay)
	if err != nil {
		return err
	}
	listenAddr, err := net.ResolveTCPAddr("tcp", *listen)
	if err != nil || !listenAddr.IP.IsLoopback() {
		return errors.New("--listen must be a loopback TCP address")
	}
	var options []libp2p.Option
	if *path == "relay" {
		options = append(options, libp2p.ConnectionGater(relayOnly{target: target.ID}))
	} else {
		options = append(options, libp2p.EnableHolePunching())
	}
	node, err := startPeer(*keyPath, options...)
	if err != nil {
		return err
	}
	defer node.Close()
	if relay != nil && *path == "auto" {
		prepareHolePunch(ctx, node, *relay)
	}
	listener, err := net.ListenTCP("tcp", listenAddr)
	if err != nil {
		return err
	}
	defer listener.Close()
	log.Printf("listening=%s peer=%s mode=%s", listener.Addr(), target.ID, *path)
	return forward(ctx, node, target, listener)
}

func startPeer(keyPath string, options ...libp2p.Option) (host.Host, error) {
	key, err := readIdentity(keyPath)
	if err != nil {
		return nil, err
	}
	base := []libp2p.Option{
		libp2p.Identity(key),
		libp2p.DisableMetrics(),
		libp2p.ListenAddrStrings("/ip4/0.0.0.0/udp/0/quic-v1", "/ip6/::/udp/0/quic-v1",
			"/ip4/0.0.0.0/tcp/0", "/ip6/::/tcp/0"),
	}
	return libp2p.New(append(base, options...)...)
}

func parsePeers(list string) (peerSet, error) {
	peers := make(peerSet)
	for _, text := range strings.Split(list, ",") {
		id, err := peer.Decode(strings.TrimSpace(text))
		if err != nil {
			return nil, fmt.Errorf("--allow requires valid peer IDs: %w", err)
		}
		peers[id] = struct{}{}
	}
	return peers, nil
}

func parseAddress(text string) (*peer.AddrInfo, error) {
	info, err := peer.AddrInfoFromString(text)
	if err != nil {
		return nil, err
	}
	if len(info.Addrs) == 0 || isCircuit(info.Addrs[0]) {
		return nil, errors.New("expected a direct multiaddr including a peer ID")
	}
	return info, nil
}

func parseRelay(text string) (*peer.AddrInfo, error) {
	if text == "" {
		return nil, nil
	}
	info, err := parseAddress(text)
	if err != nil {
		return nil, fmt.Errorf("--relay: %w", err)
	}
	return info, nil
}

func destination(serverID, direct string, relay *peer.AddrInfo) (peer.AddrInfo, error) {
	id, err := peer.Decode(serverID)
	if err != nil {
		return peer.AddrInfo{}, fmt.Errorf("--peer requires a valid server peer ID: %w", err)
	}
	target := peer.AddrInfo{ID: id}
	if direct != "" {
		info, err := parseAddress(direct)
		if err != nil {
			return target, fmt.Errorf("--direct: %w", err)
		}
		if info.ID != id {
			return target, errors.New("--direct must match --peer")
		}
		target.Addrs = append(target.Addrs, info.Addrs...)
	}
	if relay != nil {
		tail := ma.StringCast("/p2p/" + relay.ID.String() + "/p2p-circuit")
		for _, addr := range relay.Addrs {
			target.Addrs = append(target.Addrs, addr.Encapsulate(tail))
		}
	}
	if len(target.Addrs) == 0 {
		return target, errors.New("--relay or --direct is required")
	}
	return target, nil
}

func printAddresses(node host.Host) {
	addrs, err := peer.AddrInfoToP2pAddrs(&peer.AddrInfo{ID: node.ID(), Addrs: node.Addrs()})
	if err != nil {
		log.Printf("could not format listen addresses: %v", err)
		return
	}
	for _, addr := range addrs {
		log.Print(addr)
	}
}
