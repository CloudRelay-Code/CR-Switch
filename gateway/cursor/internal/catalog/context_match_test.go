package catalog

import "testing"

func TestContextWindowPreservesSmallerSetting(t *testing.T) {
	for _, c := range []struct{ configured, known, want int }{
		{0, 128000, 128000}, {64000, 128000, 64000},
		{256000, 128000, 128000}, {64000, 0, 64000},
	} {
		if got := matchedContext(c.configured, c.known); got != c.want {
			t.Errorf("matchedContext(%d, %d) = %d, want %d", c.configured, c.known, got, c.want)
		}
	}
}
