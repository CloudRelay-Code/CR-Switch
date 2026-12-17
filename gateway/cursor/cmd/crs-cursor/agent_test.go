package main

import (
	"bytes"
	"io"
	"strings"
	"testing"
)

func TestAgentRejectsExtraArguments(t *testing.T) {
	if err := run([]string{"agent", "--listen=0.0.0.0"}, strings.NewReader(""), io.Discard); err == nil {
		t.Fatal("accepted a network override")
	}
}
func TestAgentLifetime(t *testing.T) {
	var out bytes.Buffer
	err := run([]string{"agent"}, strings.NewReader("{\"kind\":\"check\"}\n"), &out)
	if err != nil || !strings.Contains(out.String(), "\"ready\"") ||
		strings.Contains(out.String(), "PRIVATE KEY") {
		t.Fatal("bad ready or EOF")
	}
}

func TestAgentRequiresSupervision(t *testing.T) {
	for _, in := range []string{"", "{}", "{\"kind\":\"reply\"}", "{\"kind\":\"start\",\"listen\":\"0.0.0.0\"}", "{\"kind\":\"check\"}\n{\"kind\":\"start\"}"} {
		if err := run([]string{"agent"}, strings.NewReader(in), io.Discard); err == nil {
			t.Fatalf("invalid pipe: %q", in)
		}
	}
}
