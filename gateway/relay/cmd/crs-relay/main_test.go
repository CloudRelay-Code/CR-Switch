package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestVersionCommand(t *testing.T) {
	var output bytes.Buffer
	if err := run([]string{"version"}, strings.NewReader(""), &output); err != nil {
		t.Fatalf("run: %v", err)
	}
	var decoded map[string]string
	if err := json.Unmarshal(output.Bytes(), &decoded); err != nil {
		t.Fatalf("decode %q: %v", output.String(), err)
	}
	if decoded["name"] != "crs-relay" || decoded["version"] != "1" {
		t.Fatalf("output = %v", decoded)
	}
}

func TestUnknownCommandsAreRefused(t *testing.T) {
	for _, args := range [][]string{{}, {"serve-now"}, {"--help"}} {
		if err := run(args, strings.NewReader(""), &bytes.Buffer{}); err == nil {
			t.Fatalf("run(%v) accepted an unknown command", args)
		}
	}
}

func TestServeRequiresAPublicHost(t *testing.T) {
	t.Setenv("CRS_RELAY_SECRET", strings.Repeat("s", 40))
	err := run([]string{"serve", "--listen", "127.0.0.1:0"}, strings.NewReader(""), &bytes.Buffer{})
	if err == nil || !strings.Contains(err.Error(), "--public-host") {
		t.Fatalf("err = %v", err)
	}
}

func TestServeRequiresASecret(t *testing.T) {
	t.Setenv("CRS_RELAY_SECRET", "")
	err := run([]string{"serve", "--public-host", "remote.cloudrelay.cn"}, strings.NewReader(""), &bytes.Buffer{})
	if err == nil || !strings.Contains(err.Error(), "32") {
		t.Fatalf("err = %v", err)
	}
}

func TestServeRejectsTrailingArguments(t *testing.T) {
	t.Setenv("CRS_RELAY_SECRET", strings.Repeat("s", 40))
	err := run([]string{"serve", "--public-host", "remote.cloudrelay.cn", "extra"}, strings.NewReader(""), &bytes.Buffer{})
	if err == nil {
		t.Fatal("a trailing argument was accepted")
	}
}

func TestValidPublicHost(t *testing.T) {
	cases := map[string]string{
		"remote.cloudrelay.cn":                   "remote.cloudrelay.cn",
		" Remote.CloudRelay.CN. ":                "remote.cloudrelay.cn",
		"a.example.com":                          "a.example.com",
		"remote.cloudrelay.cn.evil/":             "",
		"remote_cloudrelay":                      "",
		"":                                       "",
		strings.Repeat("a", 64) + ".example.com": "",
	}
	for value, want := range cases {
		got, err := validPublicHost(value)
		if want == "" {
			if err == nil {
				t.Fatalf("validPublicHost(%q) accepted an invalid host", value)
			}
			continue
		}
		if err != nil || got != want {
			t.Fatalf("validPublicHost(%q) = %q, %v", value, got, err)
		}
	}
}

func TestLoadSecretPrefersTheFile(t *testing.T) {
	path := filepath.Join(t.TempDir(), "relay-secret")
	if err := os.WriteFile(path, []byte("  from-the-file-and-long-enough-to-pass \n"), 0o600); err != nil {
		t.Fatalf("write the secret file: %v", err)
	}
	secret, err := loadSecret(path, strings.Repeat("e", 40))
	if err != nil {
		t.Fatalf("loadSecret: %v", err)
	}
	if string(secret) != "from-the-file-and-long-enough-to-pass" {
		t.Fatalf("secret = %q, want the trimmed file content", secret)
	}
}

func TestLoadSecretFallsBackToTheEnvironment(t *testing.T) {
	secret, err := loadSecret("", strings.Repeat("e", 40))
	if err != nil {
		t.Fatalf("loadSecret: %v", err)
	}
	if len(secret) != 40 {
		t.Fatalf("secret length = %d", len(secret))
	}
}

func TestLoadSecretRefusesShortValues(t *testing.T) {
	if _, err := loadSecret("", "short"); err == nil {
		t.Fatal("a short secret was accepted")
	}
	path := filepath.Join(t.TempDir(), "relay-secret")
	if err := os.WriteFile(path, []byte("short"), 0o600); err != nil {
		t.Fatalf("write the secret file: %v", err)
	}
	if _, err := loadSecret(path, strings.Repeat("e", 40)); err == nil {
		t.Fatal("a short secret file was accepted")
	}
}

func TestLoadSecretReportsAMissingFile(t *testing.T) {
	if _, err := loadSecret(filepath.Join(t.TempDir(), "absent"), strings.Repeat("e", 40)); err == nil {
		t.Fatal("a missing secret file was ignored")
	}
}
