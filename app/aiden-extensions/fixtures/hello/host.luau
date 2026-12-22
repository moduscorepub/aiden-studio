-- The host half of the hello fixture: the `greet` lens, the `counter`,
-- `echo`, `layers` and `feed` blocks and two pane hooks.

local aiden = require("aiden")
local ui = aiden.ui

-- Lens `greet` (`aiden-hello *`): each output line becomes a row of a
-- three-column table, under a badge that flips when clicked.

local function words(text: string): { string }
	local out = {}
	for word in string.gmatch(text, "%S+") do
		table.insert(out, word)
	end
	return out
end

local function badge(text: string, tone: string, action: string)
	local node = ui.badge(text, tone)
	node.p = node.p or {}
	node.p.actions = { click = action }
	return node
end

aiden.lens.define("greet", {
	open = function(run, _cx)
		return { args = run.args, rows = {}, flipped = false, status = nil }
	end,
	line = function(state, l)
		local w = words(l.text)
		table.insert(state.rows, { w[1] or "", w[2] or "", w[3] or "" })
	end,
	finish = function(state, status)
		state.status = status
	end,
	view = function(state)
		local cols = {
			{ id = "a", head = "First" },
			{ id = "b", head = "Second" },
			{ id = "c", head = "Third" },
		}
		local label = if state.flipped then "Goodbye" else "Hello"
		return ui.col({
			badge(label, if state.flipped then "warning" else "accent", "flip"),
			ui.table(cols, state.rows),
		})
	end,
	event = function(state, ev, cx)
		if ev.ev == "action" and ev.act == "flip" then
			state.flipped = not state.flipped
			cx:toast("info", if state.flipped then "Goodbye" else "Hello", "hello.greet")
		end
	end,
})

-- Block `counter`: `+`/`-` change the count; ←/→ pick a button and Enter
-- presses it (clicks do too); a control `change` sets it to the form's `n`
-- plus its checked `tags` (when no radio `pick` is checked); `t` starts a
-- one-second timer that adds a "Rang" badge. The count persists through
-- `save`.

aiden.block.define("counter", {
	init = function(_cx, args, saved)
		local count = if saved and saved.count then saved.count else tonumber(args[1]) or 0
		return { count = count, selected = "+", source = args[1], rang = false }
	end,
	title = function(state)
		return string.format("Counter %d", state.count)
	end,
	view = function(state, _cx)
		local function button(label: string)
			return badge(label, if state.selected == label then "accent" else "muted", label)
		end
		local buttons = { button("-"), button("+") }
		if state.rang then
			table.insert(buttons, badge("Rang", "warning", "rang"))
		end
		local children = {
			ui.text({ ui.span("Count: ", "muted"), ui.span(tostring(state.count), "strong num") }),
			ui.row(buttons),
		}
		if state.source and tonumber(state.source) == nil then
			table.insert(children, ui.text({ ui.path(state.source) }))
		end
		return { main = ui.col(children) }
	end,
	key = function(state, key, cx)
		local press = key.text or key.name
		if press == "+" or press == "-" then
			state.count += if press == "+" then 1 else -1
			return true
		elseif press == "t" then
			aiden.timer(1000, function()
				state.rang = true
				cx:render()
			end)
			return true
		elseif key.name == "left" or key.name == "right" then
			state.selected = if key.name == "left" then "-" else "+"
			return true
		elseif key.name == "enter" then
			state.count += if state.selected == "+" then 1 else -1
			return true
		end
		return false
	end,
	event = function(state, ev, _cx)
		if ev.ev == "action" and (ev.act == "+" or ev.act == "-") then
			state.selected = ev.act
			state.count += if ev.act == "+" then 1 else -1
		elseif ev.ev == "change" and ev.values and ev.values.pick == nil then
			state.count = tonumber(ev.values.n) + #ev.values.tags
		end
	end,
	save = function(state)
		return { count = state.count }
	end,
})

-- Block `echo`: a deterministic chat that answers each prompt with itself.
-- A prompt comes as a `send` event (Aiden's, Companion's, a plugin's) or from
-- the composer's editor (Enter). 300 ms later the turn gets its reply: two
-- finished thoughts, two tools, then the answer. The block reports
-- `working` while a turn runs and `done` after; its turns persist.

local ECHO_DELAY = 300

-- `node` with `props` added.
local function with(node, props: { [string]: any })
	node.p = node.p or {}
	for key, value in props do
		node.p[key] = value
	end
	return node
end

-- The nodes of turn `i` for `main`.
local function turn_nodes(i: number, turn, out: { any })
	local id = "t" .. i
	table.insert(out, with(ui.col({ ui.text({ ui.span(turn.prompt) }) }), {
		key = id .. "-prompt",
		chatPart = "prompt",
	}))
	if not turn.replied then
		return
	end
	local function thought(key: string, head: string, text: string, took: number)
		return with(ui.section({ ui.span(head) }, { ui.md(text) }), {
			key = key,
			chatPart = "thought",
			took = took,
		})
	end
	table.insert(out, with(ui.col({
		thought("a", "Reading the prompt", string.format("It is %d bytes long.", #turn.prompt), 120),
		thought("b", "Planning the answer", "Say it back as it came.", 80),
	}), { key = id .. "-work", chatPart = "reply" }))
	table.insert(out, ui.node("tool", {
		key = id .. "-read",
		name = "read",
		title = "Read",
		status = "done",
		took = 40,
		target = "prompt",
	}))
	table.insert(out, ui.node("tool", {
		key = id .. "-write",
		name = "write",
		title = "Echo",
		status = "done",
		took = 60,
		target = "answer",
	}))
	table.insert(out, with(ui.col({ ui.md("You said: " .. turn.prompt) }), {
		key = id .. "-answer",
		chatPart = "reply",
	}))
end

-- Starts a turn for `prompt`; the reply follows after `ECHO_DELAY`.
local function submit(state, prompt: string, cx)
	if prompt == "" or state.busy then
		return
	end
	local turn = { prompt = prompt, replied = false }
	table.insert(state.turns, turn)
	state.busy = true
	cx:status("working", { msg = "Echoing" })
	aiden.timer(ECHO_DELAY, function()
		turn.replied = true
		state.busy = false
		cx:status("done", { msg = "Echoed" })
		cx:render()
	end)
end

-- Sets the draft to `text`, remembering the old one for `undo`.
local function set_draft(state, text: string)
	table.insert(state.undo, state.draft)
	state.draft = text
end

aiden.block.define("echo", {
	chat = true,
	mode = "inline",
	features = { "edit", "undo", "send" },
	init = function(_cx, _args, saved)
		local turns = {}
		local saved_turns = if saved and saved.turns then saved.turns else {}
		for _, turn in saved_turns do
			-- A reply its timer never brought (the block restarted) comes now.
			table.insert(turns, { prompt = turn.prompt, replied = true })
		end
		return { turns = turns, draft = "", undo = {}, busy = false }
	end,
	title = function(_state)
		return "Echo"
	end,
	view = function(state, _cx)
		local main = {}
		if #state.turns == 0 then
			table.insert(main, with(ui.card({ ui.span("Echo") }, {
				ui.text({ ui.span("Send a prompt: Echo answers with it.", "muted") }),
			}), { key = "welcome", chatPart = "welcome" }))
		end
		for i, turn in state.turns do
			turn_nodes(i, turn, main)
		end
		local composer = ui.node("col", { key = "composer", composerPart = "composer" }, {
			ui.node("editor", {
				key = "draft",
				text = state.draft,
				placeholder = "Ask Echo",
				sendable = not state.busy,
			}),
			ui.node("row", { key = "bar", composerPart = "bar" }, {
				ui.node("text", { key = "model", composerPart = "model", text = "echo-1" }),
			}),
		})
		return { main = ui.col(main), dock = ui.col({ composer }) }
	end,
	key = function(state, key, cx)
		if key.name == "enter" and not key.shift then
			local prompt = state.draft
			if prompt == "" or state.busy then
				return false
			end
			set_draft(state, "")
			submit(state, prompt, cx)
			return true
		elseif key.name == "backspace" and state.draft ~= "" then
			set_draft(state, string.sub(state.draft, 1, -2))
			return true
		elseif key.text and not key.ctrl and not key.meta then
			set_draft(state, state.draft .. key.text)
			return true
		end
		return false
	end,
	event = function(state, ev, cx)
		if ev.ev == "send" then
			submit(state, ev.text, cx)
		elseif ev.ev == "edit" then
			local before, after = string.sub(state.draft, 1, ev.from), string.sub(state.draft, ev.to + 1)
			set_draft(state, before .. ev.text .. after)
		elseif ev.ev == "undo" and #state.undo > 0 then
			state.draft = table.remove(state.undo)
		end
	end,
	save = function(state)
		local turns = {}
		for _, turn in state.turns do
			table.insert(turns, { prompt = turn.prompt })
		end
		return { turns = turns }
	end,
})

-- Block `layers`: a `drag` column of layers the user reorders by dragging
-- one (a finger holds it first), over a column of facts that take a layer
-- dropped on them (`drop`). Aiden sends one `action` on the release and
-- nothing while the layer moves; the order persists through `save`.

local LAYERS = "main.layers."
local FACTS = "main.facts."

-- The key of child `id` of the container whose ids start with `prefix`.
local function child_key(id: string, prefix: string): string?
	if string.sub(id, 1, #prefix) == prefix then
		return string.sub(id, #prefix + 1)
	end
	return nil
end

aiden.block.define("layers", {
	init = function(_cx, _args, saved)
		return {
			layers = if saved and saved.layers then saved.layers else { "a", "b", "c" },
			facts = if saved and saved.facts then saved.facts else { "x", "y" },
		}
	end,
	title = function(state)
		return "Layers " .. table.concat(state.layers, " ")
	end,
	view = function(state, _cx)
		local layers = {}
		for _, name in state.layers do
			table.insert(layers, with(ui.text({ ui.span("Layer " .. name) }), { key = name }))
		end
		local facts = {}
		for _, name in state.facts do
			table.insert(facts, with(ui.text({ ui.span("Fact " .. name) }), { key = name, drop = "move-fact" }))
		end
		return {
			main = ui.col({
				ui.text({ ui.span("Order: ", "muted"), ui.span(table.concat(state.layers, " ")) }),
				ui.node("col", { key = "layers", drag = "reorder-layer" }, layers),
				ui.node("col", { key = "facts" }, facts),
			}),
		}
	end,
	event = function(state, ev, _cx)
		if ev.ev ~= "action" then
			return
		end
		if ev.act == "reorder-layer" then
			-- `id` is the column, `item` the layer dragged, `value` its new
			-- 0-based index.
			local key = child_key(ev.item, ev.id .. ".")
			local from = key and table.find(state.layers, key)
			if from then
				table.remove(state.layers, from)
				table.insert(state.layers, ev.value + 1, key)
			end
		elseif ev.act == "move-fact" then
			-- `id` is the fact dropped on, `item` the layer, `value` "before"
			-- or "after".
			local key = child_key(ev.item, LAYERS)
			local target = child_key(ev.id, FACTS)
			local from = key and table.find(state.layers, key)
			local at = target and table.find(state.facts, target)
			if from and at then
				table.remove(state.layers, from)
				table.insert(state.facts, if ev.value == "after" then at + 1 else at, key)
			end
		end
	end,
	save = function(state)
		return { layers = state.layers, facts = state.facts }
	end,
})

-- Block `feed`: a chat-like `scroll` that reports where it rests
-- (`report`). Coming to rest within 40 px of the top loads 20 older
-- messages above, and the status line says where the view last rested.
-- "Newest" and "Oldest" take the view to its end and its start with the
-- `scroll` op.

local FEED_PAGE = 20

aiden.block.define("feed", {
	init = function(_cx, _args, _saved)
		return { first = 41, last = 60, loaded = 0, rest = nil }
	end,
	title = function(_state)
		return "Feed"
	end,
	view = function(state, _cx)
		local messages = {}
		for n = state.first, state.last do
			table.insert(messages, with(ui.text({ ui.span(string.format("Message %d", n)) }), { key = "m" .. n }))
		end
		local rest = state.rest
		local status = if rest
			then string.format("Rested %d px from the top, %d px above the end; %d older loaded", rest.top,
				rest.content.h - rest.view.h - rest.top, state.loaded)
			else "Scroll the feed"
		return {
			main = ui.col({
				with(ui.text({ ui.span(status, "muted") }), { key = "status" }),
				ui.row({ badge("Newest", "accent", "newest"), badge("Oldest", "accent", "oldest") }),
				ui.node("scroll", { key = "feed", report = true, max = { h = "12lines" } }, messages),
			}),
		}
	end,
	event = function(state, ev, cx)
		if ev.ev == "action" and (ev.act == "newest" or ev.act == "oldest") then
			cx:frame({ { "scroll", "main.feed", if ev.act == "newest" then "end" else "start" } })
		elseif ev.ev == "scroll" and ev.id == "main.feed" then
			state.rest = ev.value
			if ev.value.top < 40 and state.first > 1 then
				local first = math.max(1, state.first - FEED_PAGE)
				state.loaded += state.first - first
				state.first = first
			end
		end
	end,
})

-- Hooks: remember the last finished command; mark shells with HELLO=1
-- (slowly when HELLO_SLOW=1, which the 50 ms spawn budget skips).

aiden.on("command_finished", function(ev, _cx)
	aiden.kv.set("last", { line = ev.line, status = ev.status })
end)

aiden.on("spawn", function(spec)
	if spec.env.HELLO_SLOW == "1" then
		local started = aiden.now()
		while aiden.now() - started < 200 do
		end
	end
	spec.env.HELLO = "1"
	return spec
end)
