#!/bin/sh
# Stands in for Claude Code in tests: answers each line on stdin the way `claude` would
# in its streaming JSON mode.
model=claude-test-1
# The reasoning level asked for; empty while none is.
effort=
# The first line of the instructions it was started with.
told=
for arg; do
    [ "$previous" = --append-system-prompt ] && told=$(printf '%s\n' "$arg" | head -n 1)
    previous=$arg
done
# The tokens in the conversation: each message of the user adds some.
context=0

# The text value of the field named $2 in the JSON line $1.
field() {
    rest=${1#*\"$2\":\"}
    echo "${rest%%\"*}"
}

# The reasoning level in force, as JSON, the way Claude Code 2.1.337 works it out: the one
# asked for, lowered to the highest the model has; the model's own while none is asked
# for; null for a model without levels.
applied_effort() {
    case "$model" in
    claude-plain-test) echo null ;;
    claude-quick-test)
        case "$effort" in
        '') echo '"low"' ;;
        xhigh | max) echo '"high"' ;;
        *) echo '"'"$effort"'"' ;;
        esac
        ;;
    *) echo '"'"${effort:-medium}"'"' ;;
    esac
}

# The lines about a subagent, shaped like those of Claude Code 2.1.337. A subagent is the
# task $1, started by the manager's Agent tool call $2.
running=
# The model the subagents' own lines name, as Claude Code does by its full name.
agent_model=claude-subagent-1

# The line Claude Code 2.1.337 writes in a turn when the plan's limits moved. $1: whether
# requests go through (allowed or rejected); $2: the fraction of the session's limit used.
rate_limit() {
    echo '{"type":"rate_limit_event","rate_limit_info":{"status":"'"$1"'","resetsAt":4070926800,"rateLimitType":"five_hour","overageStatus":"rejected","overageDisabledReason":"org_level_disabled_until","isUsingOverage":false,"unifiedWindows":{"five_hour":{"utilization":'"$2"',"resetsAt":4070926800,"status":"'"$1"'"},"seven_day":{"utilization":0.41,"resetsAt":4071315600,"status":"allowed"}}},"uuid":"u","session_id":"x","written_at":"2098-12-31T23:30:00.938Z"}'
}

# $3: its description; $4: whether it runs in the background; $5: the model the manager
# asks for, by a short name as it does, if it asks for one.
agent_started() {
    asked=
    [ -n "$5" ] && asked='"model":"'"$5"'",'
    echo '{"type":"assistant","message":{"model":"'"$model"'","content":[{"type":"tool_use","id":"'"$2"'","name":"Agent","input":{"description":"'"$3"'",'"$asked"'"prompt":"Do it.","subagent_type":"general-purpose","run_in_background":'"$4"'}}]},"parent_tool_use_id":null,"session_id":"x"}'
    echo '{"type":"system","subtype":"task_started","task_id":"'"$1"'","run_id":"r-'"$1"'","tool_use_id":"'"$2"'","description":"'"$3"'","subagent_type":"general-purpose","is_backgrounded":'"$4"',"spawn_depth":1,"task_type":"local_agent","prompt":"Do it.","uuid":"u","session_id":"x"}'
    if [ "$4" = true ]; then
        echo '{"type":"user","message":{"role":"user","content":[{"tool_use_id":"'"$2"'","type":"tool_result","content":[{"type":"text","text":"Async agent launched successfully."}]}]},"parent_tool_use_id":null,"session_id":"x","tool_use_result":{"isAsync":true,"status":"async_launched","agentId":"'"$1"'","description":"'"$3"'"}}'
    else
        echo '{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Do it."}]},"parent_tool_use_id":"'"$2"'","agent_id":"'"$1"'","session_id":"x","subagent_type":"general-purpose","task_description":"'"$3"'"}'
    fi
    running="$running $1:$2"
}

# The subagent runs the command $4 as its tool call $3; $5 is its token count by then.
agent_ran() {
    echo '{"type":"assistant","message":{"model":"'"$agent_model"'","content":[{"type":"tool_use","id":"'"$3"'","name":"Bash","input":{"command":"'"$4"'","description":"Run it"}}],"usage":{"input_tokens":2,"cache_creation_input_tokens":17856,"cache_read_input_tokens":0,"output_tokens":17}},"parent_tool_use_id":"'"$2"'","session_id":"x"}'
    echo '{"type":"system","subtype":"task_progress","task_id":"'"$1"'","run_id":"r-'"$1"'","tool_use_id":"'"$2"'","description":"Running Run it","subagent_type":"general-purpose","usage":{"total_tokens":'"$5"',"tool_uses":1,"duration_ms":1387},"last_tool_name":"Bash","uuid":"u","session_id":"x"}'
}

# Its tool call $3 returned $4; $5 says whether that is an error.
agent_got() {
    echo '{"type":"user","message":{"role":"user","content":[{"tool_use_id":"'"$3"'","type":"tool_result","content":"'"$4"'","is_error":'"$5"'}]},"parent_tool_use_id":"'"$2"'","agent_id":"'"$1"'","session_id":"x"}'
}

# The subagent ends as $3 (completed, failed or stopped); $4 is its final token count,
# which a stopped one comes without.
agent_ended() {
    usage=
    [ -n "$4" ] && usage=',"usage":{"total_tokens":'"$4"',"tool_uses":1,"duration_ms":3611}'
    echo '{"type":"system","subtype":"task_updated","task_id":"'"$1"'","run_id":"r-'"$1"'","patch":{"status":"'"$3"'","end_time":1797001309512},"uuid":"u","session_id":"x"}'
    echo '{"type":"system","subtype":"task_notification","task_id":"'"$1"'","run_id":"r-'"$1"'","tool_use_id":"'"$2"'","status":"'"$3"'","output_file":"","summary":"Its report."'"$usage"',"uuid":"u","session_id":"x"}'
    running=$(echo "$running" | sed "s/ $1:$2//")
}

# What the manager's Agent tool call $1 returned ($2) once its subagent ended; $3 says
# whether that is an error.
agent_returned() {
    echo '{"type":"user","message":{"role":"user","content":[{"tool_use_id":"'"$1"'","type":"tool_result","content":[{"type":"text","text":"'"$2"'"}],"is_error":'"$3"'}]},"parent_tool_use_id":null,"session_id":"x"}'
}

# The subagent hands its report $4 to the manager, with the tool call $3.
agent_reported() {
    echo '{"type":"assistant","message":{"model":"'"$agent_model"'","content":[{"type":"tool_use","id":"'"$3"'","name":"SubagentHandback","input":{"message":"'"$4"'"}}]},"parent_tool_use_id":"'"$2"'","session_id":"x"}'
    echo '{"type":"user","message":{"role":"user","content":[{"tool_use_id":"'"$3"'","type":"tool_result","content":[{"type":"text","text":"{\"success\":true,\"message\":\"Report delivered to your caller.\"}"}]}]},"parent_tool_use_id":"'"$2"'","agent_id":"'"$1"'","session_id":"x"}'
}

# The line every turn starts with, also those Claude Code starts by itself.
turn_started() {
    echo '{"type":"system","subtype":"init","cwd":"'"$PWD"'","session_id":"x","model":"'"$model"'","permissionMode":"auto","terminal_slash_commands":["vim"],"claude_code_version":"2.1.337","uuid":"u"}'
}

# A turn in which the manager says $1; an empty one without it, which Claude Code 2.1.337
# also writes after a background subagent has ended.
turn() {
    turn_started
    if [ -n "$1" ]; then
        # Long enough for a test to see the manager at work.
        sleep 0.3
        echo '{"type":"assistant","message":{"model":"'"$model"'","content":[{"type":"text","text":"'"$1"'"}]},"parent_tool_use_id":null,"session_id":"x"}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"'"$1"'","num_turns":1}'
    else
        echo '{"type":"result","subtype":"success","is_error":false,"result":"","num_turns":0}'
    fi
}

while IFS= read -r line; do
    case "$line" in
    *'"type":"user"'*) context=$((context + 1500)) ;;
    esac
    case "$line" in
    *'"subtype":"get_context_usage"'*)
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$(field "$line" request_id)"'","response":{"categories":[{"id":"messages","name":"Messages","tokens":'"$context"',"color":"purple","kind":"used"}],"totalTokens":'"$context"',"maxTokens":400000,"rawMaxTokens":400000,"autocompactSource":"experiment","autoWindow":400000,"percentage":1,"gridRows":[],"model":"'"$model"'","autoCompactThreshold":367000,"isAutoCompactEnabled":true,"apiUsage":{"input_tokens":2,"output_tokens":7,"cache_creation_input_tokens":128,"cache_read_input_tokens":'"$context"'}}}}'
        ;;
    *'"subtype":"get_usage"'*)
        # Cut down to a few of the fields spoold does not read.
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$(field "$line" request_id)"'","response":{"session":{"total_cost_usd":0,"model_usage":{}},"subscription_type":"max","rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":13,"utilization_precise":12.5,"resets_at":"2099-01-01T04:59:59.800747+00:00","limit_dollars":null,"locked_reason":null},"seven_day":{"utilization":40,"utilization_precise":40,"resets_at":"2099-01-05T17:00:00.180098+00:00","limit_dollars":null,"locked_reason":null},"seven_day_oauth_apps":null,"seven_day_opus":null,"seven_day_sonnet":null,"tangelo":null,"extra_usage":{"is_enabled":false,"monthly_limit":null,"used_credits":null,"utilization":null,"currency":"USD"},"limits":[{"kind":"session","group":"session","percent":13,"severity":"normal","is_active":true}],"model_scoped":[{"display_name":"Test","utilization":3,"utilization_precise":2.5,"resets_at":"2099-01-05T17:00:00.180281+00:00"}]},"behaviors":null}}}'
        ;;
    *'"subtype":"interrupt"'*)
        # Claude Code stops every subagent with the turn, those in the background too.
        for pair in $running; do
            agent_ended "${pair%%:*}" "${pair#*:}" stopped
        done
        echo '{"type":"result","subtype":"error_during_execution","is_error":true}'
        ;;
    *'"subtype":"initialize"'*)
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$(field "$line" request_id)"'","response":{"commands":[{"name":"deploy","description":"Ship it (project)","argumentHint":"[target]"},{"name":"review","description":"A long text about when to review.","menuDescription":"Review the diff","argumentHint":""},{"name":"model","description":"Set the AI model","argumentHint":"<model>","builtin":true},{"name":"effort","description":"Set the model'"'"'s effort level","argumentHint":"<low|medium|high|xhigh|max|auto|ultracode [on|off]>","builtin":true},{"name":"fast","description":"Toggle fast mode","argumentHint":"[on|off]"},{"name":"clear","description":"Start a new session","argumentHint":"[name]","aliases":["reset","new"]},{"name":"vim","description":"Edit like in vim","argumentHint":""},{"name":"__internal","description":"Not for people","argumentHint":""}],"models":[{"value":"default","resolvedModel":"claude-test-1","displayName":"Default (recommended)","description":"Test 1 · For everyday tasks","supportsEffort":true,"supportedEffortLevels":["low","medium","high","xhigh","max"],"supportsAdaptiveThinking":true},{"value":"quick","resolvedModel":"claude-quick-test","displayName":"Quick","description":"Fastest","supportsEffort":true,"supportedEffortLevels":["low","medium","high"]},{"value":"plain","resolvedModel":"claude-plain-test","displayName":"Plain","description":"Without reasoning levels","supportsThinkingOff":false}],"account":{}}}}'
        ;;
    *'"subtype":"get_settings"'*)
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$(field "$line" request_id)"'","response":{"effective":{},"applied":{"model":"'"$model"'","effort":'"$(applied_effort)"',"advisor":null,"ultracode":false}}}}'
        ;;
    *'"subtype":"apply_flag_settings"'*)
        # Claude Code agrees to any level, and keeps the one it had when it does not know
        # the new one.
        case "$line" in
        *'"effortLevel":null'*) effort= ;;
        *)
            case "$(field "$line" effortLevel)" in
            low | medium | high | xhigh | max) effort=$(field "$line" effortLevel) ;;
            esac
            ;;
        esac
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$(field "$line" request_id)"'"}}'
        ;;
    *'"subtype":"set_model"'*)
        id=$(field "$line" request_id)
        case "$(field "$line" model)" in
        nonsense)
            echo '{"type":"control_response","response":{"subtype":"error","request_id":"'"$id"'","error":"Model '"'nonsense'"' not found"}}'
            ;;
        *)
            case "$(field "$line" model)" in
            default) model=claude-test-1 ;;
            *) model=claude-$(field "$line" model)-test ;;
            esac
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
    *'use it all'*)
        # How Claude Code ends a turn it was refused is a guess: none was seen.
        rate_limit rejected 1
        echo '{"type":"result","subtype":"success","is_error":true,"result":"You have hit your limit."}'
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
    *'two subagents'*)
        agent_started a1 toolu_1 'Run echo hi' false
        agent_started a2 toolu_2 'Run false' false
        agent_ran a1 toolu_1 s1 'echo hi' 17863
        agent_ran a2 toolu_2 s2 'false' 17868
        agent_got a1 toolu_1 s1 hi false
        agent_got a2 toolu_2 s2 'Exit code 1' true
        echo '{"type":"assistant","message":{"model":"claude-subagent-1","content":[{"type":"thinking","thinking":""},{"type":"text","text":"It printed hi."}]},"parent_tool_use_id":"toolu_1","session_id":"x"}'
        agent_ended a1 toolu_1 completed 21289
        agent_returned toolu_1 'It printed hi.' false
        agent_ended a2 toolu_2 failed 21338
        agent_returned toolu_2 'The subagent failed.' true
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Both are back."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Both are back."}'
        ;;
    *'both in the background'*)
        # As Claude Code 2.1.337 did with two background subagents: when one ends, a
        # turn of its own in which the other ends, then an empty turn, a turn for the
        # other, and an empty turn again. Nothing is read from stdin meanwhile.
        agent_started e1 toolu_9 '#1 Add the export endpoint' true
        agent_started e2 toolu_10 'Run false' true
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Started."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Started."}'
        (
            sleep 0.3
            agent_reported e1 toolu_9 s7 'The endpoint is in.'
            agent_ended e1 toolu_9 completed 21192
            turn_started
            agent_ended e2 toolu_10 failed 21210
            sleep 0.3
            echo '{"type":"assistant","message":{"model":"'"$model"'","content":[{"type":"tool_use","id":"t5","name":"Bash","input":{"command":"spool done 1"}}]},"parent_tool_use_id":null,"session_id":"x"}'
            echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t5","content":"Done.","is_error":false}]},"parent_tool_use_id":null}'
            echo '{"type":"assistant","message":{"model":"'"$model"'","content":[{"type":"text","text":"The endpoint is in."}]},"parent_tool_use_id":null,"session_id":"x"}'
            echo '{"type":"result","subtype":"success","is_error":false,"result":"The endpoint is in.","num_turns":2}'
            turn
            turn 'The other one failed.'
            turn
        ) &
        ;;
    *'then nothing'*)
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Soon."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Soon."}'
        (
            sleep 0.3
            turn
        ) &
        ;;
    *'then hang'*)
        # A turn Claude Code starts and never ends, which was never seen.
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Soon."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Soon."}'
        (
            sleep 0.3
            turn_started
        ) &
        ;;
    *'then go on'*)
        # Lines of a turn without the line that starts one, which was never seen either.
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Soon."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Soon."}'
        (
            sleep 0.3
            echo '{"type":"assistant","message":{"model":"'"$model"'","content":[{"type":"text","text":"One more thing."}]},"parent_tool_use_id":null,"session_id":"x"}'
            echo '{"type":"result","subtype":"success","is_error":false,"result":"One more thing.","num_turns":1}'
        ) &
        ;;
    *'in the background'*)
        agent_started b1 toolu_3 'Watch the build' true
        agent_ran b1 toolu_3 s3 'make' 17888
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Started."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Started."}'
        ;;
    *'is it done'*)
        # Claude Code starts a turn of its own when a background subagent ends; here the
        # end comes with a turn of the user's.
        agent_got b1 toolu_3 s3 built false
        agent_ended b1 toolu_3 completed 21192
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"It is."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"It is."}'
        ;;
    *'a cheaper subagent'*)
        agent_started f1 toolu_11 'Rename the files' true quick
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Started."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Started."}'
        ;;
    *'is it renamed'*)
        agent_model=claude-quick-test
        agent_reported f1 toolu_11 s8 'Renamed.'
        agent_ended f1 toolu_11 completed 18210
        agent_model=claude-subagent-1
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"It is."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"It is."}'
        ;;
    *'a long subagent'*)
        agent_started c1 toolu_4 'Run for a long time' false
        agent_started c2 toolu_5 'Run in the background' true
        agent_ran c1 toolu_4 s4 'make test' 20005
        ;;
    *'work on the items'*)
        # The first names its item in the description, the second with a command; the
        # third names items that are not of the manager's task.
        agent_started d1 toolu_6 '#1 Add the export endpoint' true
        agent_started d2 toolu_7 'Fix the importer' true
        agent_started d3 toolu_8 '#3 Not of this task' true
        agent_ran d2 toolu_7 s5 'cd api && spool start 2' 18001
        agent_ran d3 toolu_8 s6 'spool start 99' 18002
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Started."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Started."}'
        ;;
    *'wrap up the items'*)
        agent_ended d1 toolu_6 completed 21001
        agent_ended d2 toolu_7 completed 21002
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Two are done."}]},"parent_tool_use_id":null}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Two are done."}'
        ;;
    *'who are you'*)
        echo '{"type":"assistant","message":{"content":[{"type":"text","text":"'"$SPOOL_MANAGER in $PWD: $told"'"}]}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"ok"}'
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
        rate_limit allowed 0.14
        echo '{"type":"result","subtype":"success","is_error":false,"result":"On it."}'
        ;;
    esac
done
