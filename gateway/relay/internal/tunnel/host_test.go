package tunnel

import (
	"regexp"
	"strings"
	"testing"
)

func TestHostForIsStableAndDistinct(t *testing.T) {
	secret := []byte("0123456789abcdef0123456789abcdef")
	first := HostFor(secret, "42", "remote.cloudrelay.cn")
	second := HostFor(secret, "42", "remote.cloudrelay.cn")
	if first != second {
		t.Fatalf("HostFor is not stable: %q then %q", first, second)
	}
	if HostFor(secret, "43", "remote.cloudrelay.cn") == first {
		t.Fatal("two accounts received the same hostname")
	}
	if !regexp.MustCompile(`^[0-9a-f]{16}\.remote\.cloudrelay\.cn$`).MatchString(first) {
		t.Fatalf("unexpected hostname shape: %q", first)
	}
}

func TestHostForDependsOnTheSecret(t *testing.T) {
	one := HostFor([]byte("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), "42", "remote.cloudrelay.cn")
	two := HostFor([]byte("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"), "42", "remote.cloudrelay.cn")
	if one == two {
		t.Fatal("the hostname must not be derivable without the secret")
	}
	if strings.Split(one, ".")[0] == strings.Split(two, ".")[0] {
		t.Fatal("the label is the same under two different secrets")
	}
}

func TestNewNormalizesPublicHost(t *testing.T) {
	server := New([]byte("0123456789abcdef0123456789abcdef"), " Remote.CloudRelay.CN. ", nil)
	if server.publicHost != "remote.cloudrelay.cn" {
		t.Fatalf("publicHost = %q", server.publicHost)
	}
}

func TestValidLabel(t *testing.T) {
	cases := map[string]bool{
		"0123456789abcdef":  true,
		"0123456789ABCDEF":  false,
		"0123456789abcde":   false,
		"0123456789abcdef0": false,
		"g123456789abcdef":  false,
		"":                  false,
		"0123456789abcde/":  false,
	}
	for label, want := range cases {
		if got := validLabel(label); got != want {
			t.Fatalf("validLabel(%q) = %v, want %v", label, got, want)
		}
	}
}
