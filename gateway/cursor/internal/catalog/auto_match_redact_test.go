package catalog

import (
	"strings"
	"testing"
)

func TestCatalogIdentityRedactsEntireCredential(t *testing.T) {
	for _, key := range []string{"short", "long-test-credential"} {
		identity := metadataCacheKey("openai", "https://test.example/v1", key)
		if len(identity) != 64 || strings.Contains(identity, key) {
			t.Fatal("credential present in cache key")
		}
	}
}
