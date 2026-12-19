"""A tiny MCP server over stdio. Its one tool appends text to notes.txt, so a second call shows."""
import json
import sys

TOOL = {"name": "add_note", "description": "Append text to notes.txt",
        "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}

for line in sys.stdin:
    request = json.loads(line)
    if "id" not in request:
        continue
    method, params = request.get("method"), request.get("params", {})
    answer = {"jsonrpc": "2.0", "id": request["id"]}
    if method == "initialize":
        answer["result"] = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                            "serverInfo": {"name": "notes", "version": "1"}}
    elif method == "tools/list":
        answer["result"] = {"tools": [TOOL]}
    elif method == "tools/call" and params.get("name") == "add_note":
        with open("notes.txt", "a", encoding="utf-8") as notes:
            notes.write(params["arguments"]["text"])
        answer["result"] = {"content": [{"type": "text", "text": "Stored note"}]}
    else:
        answer["error"] = {"code": -32601, "message": "Method not found"}
    print(json.dumps(answer), flush=True)
