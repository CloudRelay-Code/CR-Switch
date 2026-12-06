package main

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"
)

func TestCLIInitAndVersion(t *testing.T) {
	d := t.TempDir()
	for _, args := range [][]string{{"init", "--data-dir", d}, {"init", "--data-dir", d}, {"version"}} {
		var out bytes.Buffer
		if err := run(args, strings.NewReader(""), &out); err != nil {
			t.Fatal(err)
		}
		if !json.Valid(out.Bytes()) {
			t.Fatalf("invalid JSON: %s", out.Bytes())
		}
	}
}
