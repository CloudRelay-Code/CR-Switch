// Command crs-relay is the CloudRelay public-entry relay: desktops dial in over
// WSS, public browsers reach them over HTTPS at <label>.<public-host>.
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
	"strings"
	"syscall"
	"time"

	"github.com/CloudRelay-Code/CR-Switch/gateway/relay/internal/cloudrelay"
	"github.com/CloudRelay-Code/CR-Switch/gateway/relay/internal/tunnel"
)

const version = "1"

// minSecretBytes is the shortest hostname secret accepted. The label is an
// 8-byte HMAC tag, so a short secret would make account hostnames guessable.
const minSecretBytes = 32

func run(args []string, input io.Reader, output io.Writer) error {
	if len(args) == 0 {
		return errors.New("expected a command: version, serve")
	}
	if args[0] == "version" {
		return json.NewEncoder(output).Encode(map[string]string{"name": "crs-relay", "version": version})
	}
	if args[0] != "serve" {
		return errors.New("unknown command")
	}
	flags := flag.NewFlagSet("serve", flag.ContinueOnError)
	flags.SetOutput(io.Discard)
	addr := flags.String("listen", "127.0.0.1:8080", "listen address")
	publicHost := flags.String("public-host", "", "public hostname the accounts live under, for example remote.cloudrelay.cn")
	secretFile := flags.String("relay-secret-file", "", "file holding the hostname secret")
	accountSite := flags.String("account-site", cloudrelay.DefaultSite, "CloudRelay account site")
	if err := flags.Parse(args[1:]); err != nil || flags.NArg() != 0 {
		return errors.New("supply --public-host and valid options")
	}
	host, err := validPublicHost(*publicHost)
	if err != nil {
		return err
	}
	secret, err := loadSecret(*secretFile, os.Getenv("CRS_RELAY_SECRET"))
	if err != nil {
		return err
	}
	handler := tunnel.New(secret, host, cloudrelay.NewVerifier(*accountSite))
	srv := &http.Server{
		Addr:              *addr,
		Handler:           handler,
		ReadHeaderTimeout: 10 * time.Second,
		IdleTimeout:       90 * time.Second,
		MaxHeaderBytes:    1 << 16,
		// No WriteTimeout: responses are streamed, and an upgraded WebSocket
		// outlives any fixed deadline.
	}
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

// validPublicHost checks the domain the hostnames live under.
func validPublicHost(value string) (string, error) {
	host := strings.ToLower(strings.Trim(strings.TrimSpace(value), "."))
	if host == "" {
		return "", errors.New("supply --public-host, for example remote.cloudrelay.cn")
	}
	if len(host) > 253 {
		return "", errors.New("--public-host is too long")
	}
	for _, label := range strings.Split(host, ".") {
		if label == "" || len(label) > 63 {
			return "", errors.New("--public-host is not a hostname")
		}
		for _, char := range label {
			if !(char >= 'a' && char <= 'z' || char >= '0' && char <= '9' || char == '-') {
				return "", errors.New("--public-host is not a hostname")
			}
		}
	}
	return host, nil
}

// loadSecret prefers the mounted secret file and falls back to the environment,
// so a container deployment never needs the value in a command line or image.
func loadSecret(path, fromEnv string) ([]byte, error) {
	secret := []byte(strings.TrimSpace(fromEnv))
	if path != "" {
		data, err := os.ReadFile(path)
		if err != nil {
			return nil, fmt.Errorf("read the relay secret: %w", err)
		}
		secret = []byte(strings.TrimSpace(string(data)))
	}
	if len(secret) < minSecretBytes {
		return nil, fmt.Errorf("the relay secret must be at least %d bytes", minSecretBytes)
	}
	return secret, nil
}

func main() {
	if err := run(os.Args[1:], os.Stdin, os.Stdout); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
