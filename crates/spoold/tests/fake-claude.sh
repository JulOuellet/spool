#!/bin/sh
# Stands in for Claude Code in tests: answers each line on stdin the way `claude` would
# in its streaming JSON mode.
model=claude-test-1
# The tokens in the conversation: each message of the user adds some.
context=0

# The text value of the field named $2 in the JSON line $1.
field() {
    rest=${1#*\"$2\":\"}
    echo "${rest%%\"*}"
}

while IFS= read -r line; do
    case "$line" in
    *'"type":"user"'*) context=$((context + 1500)) ;;
    esac
    case "$line" in
    *'"subtype":"get_context_usage"'*)
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$(field "$line" request_id)"'","response":{"categories":[{"id":"messages","name":"Messages","tokens":'"$context"',"color":"purple","kind":"used"}],"totalTokens":'"$context"',"maxTokens":400000,"rawMaxTokens":400000,"autocompactSource":"experiment","autoWindow":400000,"percentage":1,"gridRows":[],"model":"'"$model"'","autoCompactThreshold":367000,"isAutoCompactEnabled":true,"apiUsage":{"input_tokens":2,"output_tokens":7,"cache_creation_input_tokens":128,"cache_read_input_tokens":'"$context"'}}}}'
        ;;
    *'"subtype":"interrupt"'*)
        echo '{"type":"result","subtype":"error_during_execution","is_error":true}'
        ;;
    *'"subtype":"initialize"'*)
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$(field "$line" request_id)"'","response":{"commands":[{"name":"deploy","description":"Ship it (project)","argumentHint":"[target]"},{"name":"review","description":"A long text about when to review.","menuDescription":"Review the diff","argumentHint":""},{"name":"model","description":"Set the AI model","argumentHint":"<model>","builtin":true},{"name":"fast","description":"Toggle fast mode","argumentHint":"[on|off]"},{"name":"clear","description":"Start a new session","argumentHint":"[name]","aliases":["reset","new"]},{"name":"vim","description":"Edit like in vim","argumentHint":""},{"name":"__internal","description":"Not for people","argumentHint":""}],"models":[{"value":"default","resolvedModel":"claude-test-1","displayName":"Default (recommended)","description":"Test 1 · For everyday tasks"},{"value":"quick","resolvedModel":"claude-quick-test","displayName":"Quick","description":"Fastest"}],"account":{}}}}'
        ;;
    *'"subtype":"get_settings"'*)
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$(field "$line" request_id)"'","response":{"effective":{},"applied":{"model":"'"$model"'","effort":"medium"}}}}'
        ;;
    *'"subtype":"set_model"'*)
        id=$(field "$line" request_id)
        case "$(field "$line" model)" in
        nonsense)
            echo '{"type":"control_response","response":{"subtype":"error","request_id":"'"$id"'","error":"Model '"'nonsense'"' not found"}}'
            ;;
        *)
            model=claude-$(field "$line" model)-test
            echo '{"type":"user","isReplay":true,"message":{"role":"user","content":"<local-command-stdout>Set model</local-command-stdout>"}}'
            echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$id"'","response":{"model":"'"$model"'"}}}'
            ;;
        esac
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
        echo '{"type":"system","subtype":"init","session_id":"x","model":"'"$model"'","terminal_slash_commands":["vim"]}'
        echo '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"On "}}}'
        echo 'not json at all'
        echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t0","name":"Bash","input":{"command":"spool queue"}}]}}'
        echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t0","content":"The queue is empty.","is_error":false}]}}'
        echo '{"type":"assistant","parent_tool_use_id":null,"message":{"model":"'"$model"'","content":[{"type":"text","text":"On it."}]}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"On it."}'
        ;;
    esac
done
