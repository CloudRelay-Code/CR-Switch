package access

import "testing"

func TestTokenScopes(t *testing.T) {
	for _, c := range []struct {
		scope, supplied string
		want            bool
	}{
		{"chat", "chat-test", true}, {"admin", "admin-test", true},
		{"chat", "admin-test", false}, {"admin", "chat-test", false}, {"admin", "", false}, {"other", "admin-test", false},
	} {
		if got := Accepts(c.scope, c.supplied, "chat-test", "admin-test"); got != c.want {
			t.Errorf("scope %q got %t", c.scope, got)
		}
	}
	if Accepts("chat", "same", "same", "same") {
		t.Error("shared credentials must be rejected")
	}
}
