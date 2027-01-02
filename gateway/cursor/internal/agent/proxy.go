package agent

import (
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/pem"
	"errors"
	"io"
	"log"
	"math/big"
	"net"
	"net/http"
	"net/http/httputil"
	"net/netip"
	"path"
	"strings"
	"sync"
	"time"
)

// Peer consults the supervising process for the owner of this exact connection.
type Peer func(context.Context, uint16, uint16) bool

type instance struct {
	ln           net.Listener
	certPem      string
	outer, inner *http.Server
	upstream     *http.Transport
	cancel       context.CancelFunc
	once         sync.Once
}

func (s *instance) Close() error {
	s.once.Do(func() {
		s.cancel()
		_ = s.ln.Close()
		_ = s.outer.Close()
		_ = s.inner.Close()
		s.upstream.CloseIdleConnections()
	})
	return nil
}

// Trust only the exact self-signed leaf, never a general purpose signing key.
func sessionLeaf() (tls.Certificate, string, error) {
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		return tls.Certificate{}, "", err
	}
	serial, err := rand.Int(rand.Reader, new(big.Int).Lsh(big.NewInt(1), 128))
	if err != nil {
		return tls.Certificate{}, "", err
	}
	now := time.Now()
	// Cursor's Node 24 runtime requires a directly trusted self-signed
	// endpoint to be recognizable as self-issued. A digitalSignature-only
	// keyUsage prevents that classification. Use a named end entity with
	// serverAuth EKU, a critical CA:false constraint and exact DNS SANs.
	// The process receives only this leaf. There is no issuing CA.
	leaf := &x509.Certificate{
		Subject:      pkix.Name{CommonName: "CR-Switch local Cursor session"},
		SerialNumber: serial, DNSNames: desktopHosts,
		NotBefore: now.Add(-time.Minute), NotAfter: now.Add(24 * time.Hour),
		ExtKeyUsage:           []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth},
		BasicConstraintsValid: true, IsCA: false,
	}
	der, err := x509.CreateCertificate(rand.Reader, leaf, leaf, &key.PublicKey, key)
	if err != nil {
		return tls.Certificate{}, "", err
	}
	return tls.Certificate{Certificate: [][]byte{der}, PrivateKey: key},
		string(pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der})), nil
}

func start(parent context.Context, peer Peer, local http.Handler) (*instance, error) {
	cert, public, err := sessionLeaf()
	if err != nil {
		return nil, err
	}
	ln, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithCancel(parent)
	s := &instance{ln: ln, certPem: public, cancel: cancel, upstream: &http.Transport{
		ForceAttemptHTTP2: true, DialContext: dialPublic, IdleConnTimeout: 45 * time.Second, TLSHandshakeTimeout: 10 * time.Second,
	}}
	server := func(h http.Handler) *http.Server {
		return &http.Server{Handler: h, ReadHeaderTimeout: 10 * time.Second, MaxHeaderBytes: 64 << 10, IdleTimeout: 90 * time.Second,
			ErrorLog: log.New(io.Discard, "", 0), BaseContext: func(net.Listener) context.Context { return ctx }}
	}
	original := &httputil.ReverseProxy{Transport: s.upstream, FlushInterval: -1,
		Rewrite: func(p *httputil.ProxyRequest) {
			p.Out.URL.Scheme = "https"
			p.Out.URL.Host = strings.ToLower(p.In.TLS.ServerName)
			p.Out.Host = p.Out.URL.Host
			p.Out.Header.Del("Proxy-Authorization")
		}, ErrorHandler: func(w http.ResponseWriter, _ *http.Request, _ error) { w.WriteHeader(http.StatusBadGateway) },
	}
	s.inner = server(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.TLS == nil {
			w.WriteHeader(http.StatusMisdirectedRequest)
			return
		}
		host := strings.ToLower(r.TLS.ServerName)
		if !localRequest(r, host) {
			w.WriteHeader(http.StatusMisdirectedRequest)
			return
		}
		switch classify(host, r.Method, r.URL.Path) {
		case official:
			original.ServeHTTP(w, r)
		case inference, classic, catalog, appendRPC:
			// Keep protocol negotiation headers. Never pass the editor's login,
			// metadata or query string into an adapter.
			clean := make(http.Header)
			for _, name := range []string{"Accept", "Content-Type", "Content-Encoding", "Accept-Encoding",
				"Connect-Protocol-Version", "Connect-Content-Encoding", "Connect-Accept-Encoding", "Connect-Timeout-Ms",
				"Grpc-Encoding", "Grpc-Accept-Encoding", "Grpc-Timeout", "Te"} {
				for _, value := range r.Header.Values(name) {
					clean.Add(name, value)
				}
			}
			r.Header = clean
			r.URL.RawQuery = ""
			r.RequestURI = r.URL.Path
			local.ServeHTTP(w, r)
		default:
			w.WriteHeader(http.StatusNotImplemented)
		}
	}))
	s.outer = server(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "CONNECT" || r.ContentLength != 0 || r.URL.Host != r.Host || r.URL.User != nil {
			w.WriteHeader(http.StatusBadRequest)
			return
		}
		host, port, err := net.SplitHostPort(strings.ToLower(r.Host))
		if err != nil || port != "443" || host == "" || strings.HasSuffix(host, ".") || host == "localhost" || strings.HasSuffix(host, ".localhost") {
			w.WriteHeader(http.StatusForbidden)
			return
		}
		src, err := netip.ParseAddrPort(r.RemoteAddr)
		dst := ln.Addr().(*net.TCPAddr)
		// Both OS ownership queries match the exact IPv4 pair, including
		// 127.0.0.1 as the source. A different loopback alias is a different socket.
		if err != nil || src.Addr() != netip.AddrFrom4([4]byte{127, 0, 0, 1}) || !peer(r.Context(), src.Port(), uint16(dst.Port)) {
			w.WriteHeader(http.StatusForbidden)
			return
		}
		var remote net.Conn
		if !apiHost(host) {
			if dedicated(host) {
				w.WriteHeader(http.StatusForbidden)
				return
			}
			remote, err = dialPublic(r.Context(), "tcp", r.Host)
			if err != nil {
				w.WriteHeader(http.StatusBadGateway)
				return
			}
			defer remote.Close()
		}
		c, rw, err := w.(http.Hijacker).Hijack()
		if err != nil {
			return
		}
		if rw.Reader.Buffered() != 0 {
			c.Close()
			return
		}
		_ = c.SetDeadline(time.Now().Add(10 * time.Second))
		if _, err = io.WriteString(c, "HTTP/1.1 200 Connection Established\r\n\r\n"); err != nil {
			c.Close()
			return
		}
		_ = c.SetDeadline(time.Time{})
		if remote != nil {
			defer c.Close()
			stop := context.AfterFunc(ctx, func() { c.Close(); remote.Close() })
			defer stop()
			go func() { _, _ = io.Copy(c, remote); c.Close() }()
			_, _ = io.Copy(remote, c)
			return
		}
		client := tls.Server(c, &tls.Config{
			MinVersion: tls.VersionTLS12, NextProtos: []string{"h2", "http/1.1"},
			GetCertificate: func(hello *tls.ClientHelloInfo) (*tls.Certificate, error) {
				if !strings.EqualFold(hello.ServerName, host) {
					return nil, errors.New("server name mismatch")
				}
				return &cert, nil
			},
		})
		// net/http owns the socket after the single Accept, including HTTP/2.
		once := &singleListener{addr: c.LocalAddr(), conn: client}
		_ = s.inner.Serve(once)
		if once.conn != nil {
			c.Close()
		}
	}))
	go func() { _ = s.outer.Serve(ln) }()
	return s, nil
}

// One TLS connection per authorized CONNECT. See cursor-byok's agentListener.
type singleListener struct {
	addr net.Addr
	conn net.Conn
}

func (l *singleListener) Accept() (net.Conn, error) {
	c := l.conn
	if c == nil {
		return nil, net.ErrClosed
	}
	l.conn = nil
	return c, nil
}
func (l *singleListener) Addr() net.Addr { return l.addr }
func (l *singleListener) Close() error   { return nil }

func localRequest(r *http.Request, host string) bool {
	return apiHost(host) && strings.EqualFold(strings.TrimSuffix(r.Host, ":443"), host) &&
		r.Method != "CONNECT" && !r.URL.IsAbs() && r.URL.User == nil && r.URL.RawPath == "" &&
		strings.HasPrefix(r.URL.Path, "/") && path.Clean(r.URL.Path) == r.URL.Path
}

// Dial the exact public address that was checked, without re-resolving it
// or inheriting a proxy. Prevent CONNECT to local and link-local services.
func dialPublic(ctx context.Context, network, address string) (net.Conn, error) {
	host, port, err := net.SplitHostPort(address)
	if err != nil || port != "443" {
		return nil, errors.New("invalid target")
	}
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	ips, err := net.DefaultResolver.LookupNetIP(ctx, "ip", host)
	if err != nil {
		return nil, err
	}
	for _, ip := range ips {
		ip = ip.Unmap()
		if !ip.IsGlobalUnicast() || ip.IsPrivate() || ip.IsLoopback() || ip.Zone() != "" ||
			netip.MustParsePrefix("100.64.0.0/10").Contains(ip) || netip.MustParsePrefix("64:ff9b::/96").Contains(ip) {
			continue
		}
		if c, e := (&net.Dialer{}).DialContext(ctx, network, net.JoinHostPort(ip.String(), port)); e == nil {
			return c, nil
		}
	}
	return nil, errors.New("unavailable destination")
}
