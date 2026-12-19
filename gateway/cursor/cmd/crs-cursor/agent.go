package main

import "github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent"

func init() { localCommands["agent"] = agent.Serve }
