package agent

import (
	"bufio"
	"context"
	"crypto/tls"
	"crypto/x509"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"strings"
	"testing"
	"time"
)

func TestPeerDenied(t *testing.T) {
	s, err := start(t.Context(), func(context.Context, uint16, uint16) bool { return false }, http.NotFoundHandler())
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	c, err := net.DialTimeout("tcp", s.ln.Addr().String(), time.Second)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(time.Second))
	fmt.Fprint(c, "CONNECT api2.cursor.sh:443 HTTP/1.1\r\nHost: api2.cursor.sh:443\r\n\r\n")
	line, _ := bufio.NewReader(c).ReadString('\n')
	if strings.Contains(line, " 200 ") {
		t.Fatal("unowned socket was accepted")
	}
}

func TestScopedProxy(t *testing.T) {
	for _, h2 := range []bool{false, true} {
		t.Run(fmt.Sprint(h2), func(t *testing.T) {
			var port uint16
			s, err := start(t.Context(), func(_ context.Context, from, to uint16) bool { return from != 0 && to == port },
				http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
					if r.Header.Get("Authorization") != "" || r.Header.Get("Cookie") != "" {
						t.Error("account credential reached local service")
					}
					fmt.Fprint(w, "catalog")
				}))
			if err != nil {
				t.Fatal(err)
			}
			defer s.Close()
			port = uint16(s.ln.Addr().(*net.TCPAddr).Port)
			proxy, _ := url.Parse("http://" + s.ln.Addr().String())
			roots := x509.NewCertPool()
			if !roots.AppendCertsFromPEM([]byte(s.certPem)) {
				t.Fatal("no temporary certificate")
			}
			tr := &http.Transport{Proxy: http.ProxyURL(proxy), TLSClientConfig: &tls.Config{RootCAs: roots}, ForceAttemptHTTP2: h2}
			defer tr.CloseIdleConnections()
			cl := &http.Client{Transport: tr, Timeout: 3 * time.Second}
			for _, tc := range []struct {
				path string
				ok   bool
			}{{"aiserver.v1.AiService/AvailableModels", true}, {"agent.v1.AgentService/RunNew", false}, {"aiserver.v1.AiService/%2FAvailableModels", false}} {
				req, _ := http.NewRequest("POST", "https://api2.cursor.sh/"+tc.path, nil)
				req.Header.Set("Authorization", "Bearer private-test")
				req.Header.Set("Cookie", "session=private-test")
				res, err := cl.Do(req)
				if err != nil {
					t.Fatal(err)
				}
				body, _ := io.ReadAll(res.Body)
				res.Body.Close()
				if (res.ProtoMajor == 2) != h2 || (string(body) == "catalog" && res.StatusCode == 200) != tc.ok {
					t.Fatal(tc, res.Proto, res.StatusCode, string(body))
				}
			}
			if err := s.Close(); err != nil {
				t.Fatal(err)
			}
			ln, err := net.Listen("tcp4", s.ln.Addr().String())
			if err != nil {
				t.Fatal("port still open", err)
			}
			ln.Close()
		})
	}
}
func TestUnsafeTargetsRejected(t *testing.T) {
	s, err := start(t.Context(), func(context.Context, uint16, uint16) bool { return true }, http.NotFoundHandler())
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	for _, addr := range []string{"127.0.0.1:443", "localhost:443", "192.168.1.1:443", "[::1]:443", "169.254.169.254:443", "api2.cursor.sh:80", "api2.cursor.sh.:443"} {
		c, err := net.DialTimeout("tcp", s.ln.Addr().String(), time.Second)
		if err != nil {
			t.Fatal(err)
		}
		c.SetDeadline(time.Now().Add(2 * time.Second))
		fmt.Fprintf(c, "CONNECT %s HTTP/1.1\r\nHost: %s\r\n\r\n", addr, addr)
		line, err := bufio.NewReader(c).ReadString('\n')
		c.Close()
		if err != nil || strings.Contains(line, " 200 ") {
			t.Fatal(addr, line, err)
		}
	}
}
