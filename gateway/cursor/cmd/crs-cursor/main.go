package main

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"syscall"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/server"
	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/store"
)

const version = "1"

var localCommands = map[string]func(io.Reader, io.Writer) error{}

func run(args []string, input io.Reader, output io.Writer) error {
	if len(args) == 0 {
		return errors.New("expected a command: version, init, serve, probe, preview, agent")
	}
	if local := localCommands[args[0]]; local != nil {
		if len(args) != 1 {
			return errors.New("local command accepts JSON on stdin")
		}
		return local(input, output)
	}
	if args[0] == "version" {
		return json.NewEncoder(output).Encode(map[string]string{"name": "crs-cursor", "version": version})
	}
	if args[0] != "init" && args[0] != "serve" {
		return errors.New("unknown command")
	}
	flags := flag.NewFlagSet(args[0], flag.ContinueOnError)
	flags.SetOutput(io.Discard)
	dir := flags.String("data-dir", "", "private data directory")
	addr := flags.String("listen", "127.0.0.1:8080", "listen address")
	if err := flags.Parse(args[1:]); err != nil || flags.NArg() != 0 || *dir == "" {
		return errors.New("supply --data-dir and valid options")
	}
	if args[0] == "init" {
		if _, err := store.Init(*dir); err != nil {
			return err
		}
		return json.NewEncoder(output).Encode(map[string]string{"chatTokenFile": filepath.Join(*dir, "chat.token"), "adminTokenFile": filepath.Join(*dir, "admin.token")})
	}
	keys, err := store.LoadTokens(*dir)
	if err != nil {
		return fmt.Errorf("load tokens: %w", err)
	}
	db, err := store.Open(*dir)
	if err != nil {
		return err
	}
	defer db.Close()
	handler, err := server.New(db, keys)
	if err != nil {
		return err
	}
	srv := &http.Server{Addr: *addr, Handler: handler, ReadHeaderTimeout: 10 * time.Second, IdleTimeout: 90 * time.Second, MaxHeaderBytes: 1 << 16}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	done := make(chan error, 1)
	go func() { done <- srv.ListenAndServe() }()
	select {
	case err := <-done:
		return err
	case <-ctx.Done():
		shutdown, cancel := context.WithTimeout(context.Background(), 20*time.Second)
		defer cancel()
		return srv.Shutdown(shutdown)
	}
}

func main() {
	if err := run(os.Args[1:], os.Stdin, os.Stdout); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
