package main

import (
	"encoding/json"
	"errors"
	"io"

	"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/configprofile"
)

func init() { localCommands["preview"] = previewProfile }
func previewProfile(input io.Reader, output io.Writer) error {
	data, err := io.ReadAll(io.LimitReader(input, configprofile.MaxJSONBytes+1))
	if err != nil {
		_ = json.NewEncoder(output).Encode(map[string]string{"errorCode": "profile_invalid_envelope"})
		return errors.New("profile_invalid_envelope")
	}
	preview, err := configprofile.PreviewJSON(data)
	if err != nil {
		_ = json.NewEncoder(output).Encode(map[string]string{"errorCode": err.Error()})
		return err
	}
	return json.NewEncoder(output).Encode(preview)
}
