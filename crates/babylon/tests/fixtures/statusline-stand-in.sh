#!/bin/sh
# A stand-in for the `statusline` binary that answers install's self-test as
# the real one does, written by hand: as Claude Code's statusline it reads
# the payload and prints two lines naming the recorded payload's model; as
# Codex's statusline server it answers each request as it comes, one line
# each, as Codex waits for it: a discovery, the handshake, the tool listing
# and one read get a reply, the notification none. Tests that need builds
# to differ add comment lines below. The self-test gives it no PATH, so it uses
# only what the shell has built in.
case "$1" in
  --version) echo 'statusline stand-in' ;;
  claude)
    while read -r _; do :; done
    echo 'Opus 5.5 | Medium'
    echo 'ctx 89%'
    ;;
  codex)
    while read -r request; do
      case "$request" in
        *'"method":"server/discover"'*) echo '{"jsonrpc":"2.0","id":0,"error":{"code":-32601,"message":"Method not found"}}' ;;
        *'"method":"initialize"'*) echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{},"resources":{}},"serverInfo":{"name":"babylon-statusline","version":"0.1.0"}}}' ;;
        *'"method":"tools/list"'*) echo '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"statusline","inputSchema":{"type":"object"},"_meta":{"openai/ui":{"entrypoints":[{"type":"statusline","resourceUri":"ui://babylon-statusline/footer"}]}}}]}}' ;;
        *'"method":"resources/read"'*) echo '{"jsonrpc":"2.0","id":3,"result":{"contents":[{"uri":"ui://babylon-statusline/footer","mimeType":"application/json","text":"{\"type\":\"col\",\"children\":[{\"type\":\"row\",\"children\":[\"GPT-6.3-Astra\"]},{\"type\":\"row\",\"children\":[\"ctx 96%\"]}]}"}]}}' ;;
      esac
    done
    ;;
  *) exit 2 ;;
esac
