package model

// CollapseTextContentParts applies the same text fallback used by the gateway.
func CollapseTextContentParts(parts []ContentPart) string { return collapseTextContentParts(parts) }
