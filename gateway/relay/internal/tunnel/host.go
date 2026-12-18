// Package tunnel accepts desktop tunnels and forwards public requests into them.
//
// Wire protocol, shared with src-tauri/crates/crs-codex-connect/src/remote_control/relay.rs:
// text frames are JSON control frames (`hello`, `req`, `end`, `pause`, `resume`,
// `close`, plus `res` / `done` from the desktop), binary frames are
// `[u32 big-endian connId][payload]`. A 101 response turns that connection into an
// opaque byte pipe so the page keeps its WebSocket.
package tunnel

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"strings"
)

// hostLabelBytes is how much of the keyed digest becomes the subdomain label.
// Eight bytes make 16 hex characters: short enough for a QR code, wide enough
// that two accounts never collide in practice.
const hostLabelBytes = 8

// HostFor derives the public hostname for an account.
//
// The secret never leaves the relay, so nobody can enumerate account hostnames
// from a user id, and the label does not reveal the id either.
func HostFor(secret []byte, accountID, publicHost string) string {
	mac := hmac.New(sha256.New, secret)
	mac.Write([]byte("crs-relay:v1:"))
	mac.Write([]byte(accountID))
	return hex.EncodeToString(mac.Sum(nil)[:hostLabelBytes]) + "." + publicHost
}

// validLabel reports whether a host label is one this relay could have issued.
func validLabel(label string) bool {
	if len(label) != hostLabelBytes*2 {
		return false
	}
	return strings.IndexFunc(label, func(r rune) bool {
		return !(r >= '0' && r <= '9' || r >= 'a' && r <= 'f')
	}) < 0
}
