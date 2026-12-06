package model

import (
	"encoding/base64"
	"fmt"
	"net/url"
	"strings"
)

const (
	contentPartTypeText  = "text"
	contentPartTypeImage = "image"
)

type ContentPart struct {
	Type  string        `json:"type"`
	Text  string        `json:"text,omitempty"`
	Image *ImageContent `json:"image,omitempty"`
}

type ImageContent struct {
	MIMEType string `json:"mime_type,omitempty"`
	URL      string `json:"url,omitempty"`
	Detail   string `json:"detail,omitempty"`
	Data     []byte `json:"data,omitempty"`
}

func hasImageContentParts(parts []ContentPart) bool {
	for _, part := range parts {
		if normalizeContentPartType(part.Type) == contentPartTypeImage {
			return true
		}
	}
	return false
}

func collapseTextContentParts(parts []ContentPart) string {
	if len(parts) == 0 {
		return ""
	}
	texts := make([]string, 0, len(parts))
	for _, part := range parts {
		if normalizeContentPartType(part.Type) != contentPartTypeText {
			continue
		}
		if strings.TrimSpace(part.Text) == "" {
			continue
		}
		texts = append(texts, part.Text)
	}
	return strings.Join(texts, "")
}

func normalizeContentPartType(value string) string {
	trimmed := strings.TrimSpace(strings.ToLower(value))
	switch trimmed {
	case "", contentPartTypeText:
		return contentPartTypeText
	case contentPartTypeImage:
		return contentPartTypeImage
	default:
		return trimmed
	}
}

func anthropicContentBlocks(message Message) ([]map[string]any, error) {
	if len(message.ContentParts) == 0 {
		if strings.TrimSpace(message.Content) == "" {
			return nil, nil
		}
		return []map[string]any{{
			"type": contentPartTypeText,
			"text": message.Content,
		}}, nil
	}

	blocks := make([]map[string]any, 0, len(message.ContentParts))
	for _, part := range message.ContentParts {
		switch normalizeContentPartType(part.Type) {
		case contentPartTypeText:
			if part.Text == "" {
				continue
			}
			blocks = append(blocks, map[string]any{
				"type": contentPartTypeText,
				"text": part.Text,
			})
		case contentPartTypeImage:
			if part.Image != nil && part.Image.URL != "" {
				blocks = append(blocks, map[string]any{"type": "image", "source": map[string]any{"type": "url", "url": part.Image.URL}})
				continue
			}
			payload, mediaType, err := resolveImageContent(part.Image)
			if err != nil {
				return nil, err
			}
			blocks = append(blocks, map[string]any{
				"type": contentPartTypeImage,
				"source": map[string]any{
					"type":       "base64",
					"media_type": mediaType,
					"data":       base64.StdEncoding.EncodeToString(payload),
				},
			})
		default:
			return nil, fmt.Errorf("unsupported anthropic content part type: %s", strings.TrimSpace(part.Type))
		}
	}
	if len(blocks) == 0 && strings.TrimSpace(message.Content) != "" {
		blocks = append(blocks, map[string]any{
			"type": contentPartTypeText,
			"text": message.Content,
		})
	}
	return blocks, nil
}

func imageContentDataURL(image *ImageContent) (string, error) {
	if image != nil && image.URL != "" {
		return image.URL, nil
	}
	payload, mediaType, err := resolveImageContent(image)
	if err != nil {
		return "", err
	}
	return "data:" + mediaType + ";base64," + base64.StdEncoding.EncodeToString(payload), nil
}

func resolveImageContent(img *ImageContent) ([]byte, string, error) {
	if img == nil || len(img.Data) == 0 {
		return nil, "", fmt.Errorf("image_url requires inline image data for this protocol")
	}
	return img.Data, img.MIMEType, nil
}
func parseImage(raw, detail string) (*ImageContent, error) {
	if strings.HasPrefix(raw, "data:") {
		head, body, ok := strings.Cut(raw, ",")
		if !ok || !strings.HasSuffix(head, ";base64") {
			return nil, fmt.Errorf("image_url must contain base64 image data")
		}
		mime := strings.TrimSuffix(strings.TrimPrefix(head, "data:"), ";base64")
		switch mime {
		case "image/png", "image/jpeg", "image/webp", "image/gif":
		default:
			return nil, fmt.Errorf("image_url media type is unsupported")
		}
		data, err := base64.StdEncoding.DecodeString(body)
		if err != nil || len(data) == 0 {
			return nil, fmt.Errorf("image_url base64 is invalid")
		}
		return &ImageContent{MIMEType: mime, Data: data, Detail: detail}, nil
	}
	u, err := url.Parse(raw)
	if err != nil || u.Host == "" || u.User != nil || (u.Scheme != "https" && u.Scheme != "http") {
		return nil, fmt.Errorf("image_url must contain an HTTP URL or caller-supplied image data")
	}
	return &ImageContent{URL: raw, Detail: detail}, nil
}
