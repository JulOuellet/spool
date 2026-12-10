#!/bin/sh
# Stands in for Claude Code in tests: answers each line on stdin the way `claude` would
# in its streaming JSON mode.
while IFS= read -r line; do
    case "$line" in
    *'"subtype":"interrupt"'*)
        echo '{"type":"result","subtype":"error_during_execution","is_error":true}'
        ;;
    *'"behavior":"allow"'*)
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Deleted."}]}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Deleted."}'
        ;;
    *control_response*)
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Left alone."}]}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Left alone."}'
        ;;
    *'"type":"image"'*)
        # Names the blocks of the message in order: "text" and each image's media type.
        seen=$(printf '%s' "$line" | grep -o '"type":"text"\|"media_type":"[^"]*"' | cut -d'"' -f4 | tr '\n' ' ')
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Seen: '"$seen"'"}]}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
        ;;
    *delete*)
        echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"spool task delete 3"}}]}}'
        echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"spool task delete 3"}}}'
        ;;
    *crash*)
        exit 1
        ;;
    *switch*)
        echo '{"type":"assistant","parent_tool_use_id":"t9","message":{"model":"claude-subagent-1","content":[]}}'
        echo '{"type":"assistant","message":{"model":"<synthetic>","content":[]}}'
        echo '{"type":"assistant","parent_tool_use_id":null,"message":{"model":"claude-test-2","content":[{"type":"text","text":"Switched."}]}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Switched."}'
        ;;
    *where*)
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"In '"$PWD"'"}]}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
        ;;
    *)
        echo '{"type":"system","subtype":"init","session_id":"x","model":"claude-test-1"}'
        echo '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"On "}}}'
        echo 'not json at all'
        echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t0","name":"Bash","input":{"command":"spool queue"}}]}}'
        echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t0","content":"The queue is empty.","is_error":false}]}}'
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"On it."}]}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"On it."}'
        ;;
    esac
done
