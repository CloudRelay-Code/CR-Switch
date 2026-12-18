"""Extract Cursor's local InferenceService wire types from the reviewed revision.

Set BYOK_SRC to the cursor-byok checkout and run this file. The other two
schemas are deliberately hand-maintained subsets. Regenerate all Go files
from gateway/cursor with protoc and protoc-gen-go v1.36.11:

    protoc -I . --go_out=. --go_opt=paths=source_relative \
        internal/agent/wire/ai/*.proto internal/agent/wire/av/*.proto
"""
import os
import re
import subprocess
from pathlib import Path

REF = "5c12b1e6a3ce1280e0482959b3bfae1ae927f27c"
OUTPUT = Path(__file__).resolve().parents[2] / "gateway/cursor/internal/agent/wire/ai/inference.proto"
ROOTS = {
    "RunInferenceClientMessage", "RunInferenceServerMessage",
    "InferenceStreamRequest", "InferenceStreamResponse",
    "BidiAppendRequest", "BidiAppendResponse", "BidiRequestId",
    "BidiPollRequest", "BidiPollResponse",
}


def extract(text: str) -> str:
    definitions = {
        m[1]: re.sub(r"(?m)^[ \t]*//.*\n", "", m[0])
        for m in re.finditer(r"^(?:message|enum) (\w+) \{.*?^\}", text, re.M | re.S)
    }
    names = ROOTS.copy()
    while True:
        more = {
            name
            for parent in names
            for name in re.findall(r"\b[A-Z][A-Za-z0-9_]*\b", definitions[parent])
            if name in definitions
        } - names
        if not more:
            break
        names.update(more)

    body = "\n\n".join(definitions[name] for name in sorted(names))
    body = body.replace("repeated .agent.v1.CursorRule non_file_rules = 6;", "reserved 6;")
    if len(names) != 108 or ".agent.v1." in body:
        raise ValueError("Unexpected schema dependencies. Review the pinned input.")
    return f"""// Generated from cursor-byok {REF} by scripts/packages/cursor_agent_schema.py.
syntax = "proto3";
package aiserver.v1;
import "google/protobuf/struct.proto";
option go_package = "github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai";

{body}
"""


if __name__ == "__main__":
    schema = subprocess.check_output(
        ["git", "-C", os.environ["BYOK_SRC"], "show", f"{REF}:proto/aiserver_v1.proto"],
        encoding="utf-8",
    )
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(extract(schema), encoding="utf-8")
