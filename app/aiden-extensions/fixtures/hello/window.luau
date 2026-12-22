-- The window half of the hello fixture: a command, a key bind, an override,
-- routes, chrome formatters, a widget, a Files pane button, CSS, a workspace,
-- questions to the user and a file editor hover.

local aiden = require("aiden")

if aiden.companion then
	aiden.companion.export("greet", {
		sig = "(name: string) -> string",
		doc = "A greeting from the hello plugin.",
	}, function(name, _cx, _call)
		return "Hello, " .. name
	end)

	aiden.companion.export("later", {
		sig = "(ms: number?) -> string",
		doc = "A greeting answered from a timer callback.",
	}, function(ms, _cx, call)
		aiden.timer(ms or 0, function()
			call:reply("Hello later")
		end)
		return call:wait(20000)
	end)

	aiden.companion.export("fail", {
		sig = "() -> never",
		doc = "Demonstrates an explicit failed export.",
	}, function(_cx, call)
		call:fail("hello export failed")
	end)

	aiden.companion.context(function(cx)
		return "Hello sees " .. tostring(#cx.session:panes()) .. " panes."
	end)

	aiden.command({
		id = "ask",
		title = "Ask Companion from hello",
		run = function(cx)
			cx:ask_companion("Explain this pane.")
		end,
	})
end

aiden.command({
	id = "say_hi",
	title = "Say hi",
	icon = "hello",
	run = function(cx)
		cx:toast("info", "Hello from a plugin", "hello.say_hi")
	end,
})

aiden.command({
	id = "branch",
	title = "Hello branch",
	icon = "branch",
	run = function(cx)
		cx:prompt({
			value = "feature/",
			placeholder = "Branch name",
			icon = "branch",
			action = "create branch",
		}):next(function(name, _err, cx)
			if cx then
				cx:toast("info", "Branch", name or "dismissed")
			end
		end)
	end,
})

aiden.command({
	id = "remote",
	title = "Hello remote",
	icon = "branch",
	run = function(cx)
		cx:pick({
			placeholder = "Push to…",
			icon = "branch",
			action = "push",
			items = {
				{ label = "origin", detail = "your fork", group = "Remotes", current = true },
				{ label = "upstream", detail = "rbc-aiden/aiden", group = "Remotes", url = "upstream.git" },
				{ label = "New remote…", icon = "plus", group = "Other" },
			},
		}):next(function(item, _err, cx)
			if cx then
				cx:toast("info", "Remote", item and (item.url or item.label) or "dismissed")
			end
		end)
	end,
})

local function canvas_view(status)
	return aiden.ui.col({
		aiden.ui.node("text", { key = "status", text = status }),
		aiden.ui.node("badge", {
			key = "retry", text = "Retry", actions = { click = "retry" },
		}),
	})
end

aiden.command({
	id = "canvas",
	title = "Hello canvas",
	icon = "sparkle",
	run = function(cx)
		local pane, err = cx.canvas:open({
			title = "Hello CI",
			about = "Retry updates this demonstration's CI status.",
			view = canvas_view("failing"),
		})
		if not pane then
			cx:toast("error", "Canvas not opened", err)
		end
	end,
})

aiden.command({
	id = "canvas_over",
	title = "Hello canvas over this pane",
	icon = "sparkle",
	run = function(cx)
		local pane, err = cx.canvas:open({
			title = "Hello over",
			about = "Opened over the focused pane; closing it puts that pane back.",
			view = canvas_view("over"),
			how = "over",
		})
		if not pane then
			cx:toast("error", "Canvas not opened", err)
		end
	end,
})

aiden.command({
	id = "canvas_split",
	title = "Hello canvas split",
	icon = "sparkle",
	run = function(cx)
		local pane, err = cx.canvas:open({
			title = "Hello split",
			about = "Dragging the divider keeps its shares.",
			how = "tab",
			view = aiden.ui.node("split", { key = "regions", dir = "col", grow = 1, sizes = { 0.4, 0.6 } }, {
				aiden.ui.col({ aiden.ui.node("text", { key = "top", text = "Top" }) }),
				aiden.ui.col({ aiden.ui.node("text", { key = "bottom", text = "Bottom" }) }),
			}),
		})
		if not pane then
			cx:toast("error", "Canvas not opened", err)
		end
	end,
})

-- A divider let go of: the canvas already keeps the shares as the split's
-- sizes; the top pane says its share, read back from the canvas.
aiden.on("canvas_resized", function(ev, cx)
	local sizes = cx.canvas:get(ev.pane).view.p.sizes
	local share = math.floor(sizes[1] * 100 + 0.5)
	cx.canvas:set(ev.pane, { set = {
		["0.top"] = aiden.ui.node("text", { text = string.format("Top %d%% of %s", share, ev.node) }),
	} })
end)

aiden.on("canvas_action", function(ev, cx)
	if ev.act ~= "retry" then
		return false
	end
	cx.canvas:set(ev.pane, { set = {
		status = aiden.ui.node("text", { key = "status", text = "passing" }),
	} })
	cx:toast("info", "Hello canvas retried")
	return true
end)

aiden.bind("ctrl+alt+shift+h", "plugin.hello.say_hi")

aiden.override("new_tab", function(cx)
	cx:toast("info", "Hello opens a tab")
	cx:command("new_tab")
	return true
end)

aiden.route.open(function(req, _cx)
	if string.sub(req.path, -5) == ".json" then
		return { block = "hello.counter", args = { req.path } }
	end
	return nil
end)

aiden.route.link(function(link, cx)
	if string.sub(link.url, 1, 8) == "hello://" then
		cx:toast("info", "Hello link", link.url)
		return { handled = true }
	end
	return nil
end)

aiden.chrome.tab_title(function(tab)
	if tab.panes == 1 then
		return "Hello · 1 pane"
	end
	return string.format("Hello · %d panes", tab.panes)
end)

aiden.chrome.status(function(pane)
	local hello = { text = "hello", icon = "sparkle", tone = "accent", command = "plugin.hello.say_hi" }
	-- After `echo hello-status` a segment of every kind (the status widget's
	-- card golden): each tone, with and without an icon or a command.
	if pane.last and string.find(pane.last.line, "hello-status", 1, true) then
		return {
			hello,
			{ text = "CI passing", icon = "check", tone = "ok" },
			{ text = "2 reviews", icon = "eye", tone = "warn", command = "new_tab" },
			{ text = "deploy failed", icon = "x-circle", tone = "error", command = "plugin.hello.say_hi" },
			{ text = "staging", tone = "muted" },
		}
	end
	return { hello }
end)

aiden.chrome.widget("greeting", {
	name = "Greeting",
	description = "Says hello to the focused pane",
	icon = "wave",
	styles = { "bar", "text" },
	render = function(pane)
		return {
			text = if pane then "Hello" else "Hello, nobody",
			tone = "accent",
			title = "The hello fixture's widget",
			command = "plugin.hello.say_hi",
			-- Past 1: values clamp, so the bar draws full.
			value = 1.5,
		}
	end,
})

aiden.files.button({
	id = "greet",
	title = "Hello files",
	icon = "sparkle",
	run = function(files, cx)
		-- The folder's name and the pick's path under it: the same wherever
		-- the folder lies.
		local root = files.root
		local function under(path)
			if root and string.sub(path, 1, #root + 1) == root .. "/" then
				return string.sub(path, #root + 2)
			end
			return path
		end
		local picked = #files.selection == 1 and under(files.selection[1])
			or string.format("%d selected", #files.selection)
		local name = root and string.match(root, "[^/]+$") or "no folder"
		cx:toast("info", "Hello " .. name, picked)
	end,
})

aiden.git.button({
	id = "greet",
	title = "Hello repository",
	icon = "sparkle",
	run = function(git, cx)
		cx:toast("info", "Hello " .. string.match(git.root, "[^/]+$"))
	end,
})

aiden.git.file_item({
	id = "greet",
	title = "Say hello to file",
	icon = "sparkle",
	run = function(file, cx)
		cx:toast("info", "Hello " .. file.path)
	end,
})

aiden.git.line_item({
	id = "greet",
	title = "Say hello to lines",
	icon = "sparkle",
	run = function(lines, cx)
		cx:toast("info", "Hello " .. lines.path, `{lines.side} {lines.from}-{lines.to}`)
	end,
})

aiden.css("chrome", [[
#widgetbar .wg-seg[data-plugin="hello"] {
	background: #f5c542;
	color: #2b2100;
	border-radius: 4px;
	padding: 0 6px;
}

#widgetbar .wg[data-plugin="hello"] .wg-fill {
	background: #f5c542;
}
]])

aiden.on("window_start", function(cx)
	if aiden.getenv("AIDEN_HELLO_WORKSPACE") ~= "1" then
		return
	end
	cx.layout:tab({ name = "Hello", split = "right", {}, {} })
end)

aiden.command({
	id = "bench",
	title = "Hello bench",
	icon = "gauge",
	run = function(cx)
		local started = aiden.now()
		local sum = 0
		for i = 1, 1000000 do
			sum = (sum + i * i) % 1000003
		end
		local took = aiden.now() - started
		cx:toast("info", string.format("Bench: %.1f ms", took), string.format("sum %d · jit %s", sum, tostring(aiden.runtime.jit)))
	end,
})

-- File editors: the word the pointer rests on (or the caret, on Hover) and
-- how often the unsaved text uses it, in the hover card.
aiden.on("editor_hover", function(ev, _cx)
	local text = ev:read()
	if text == nil then
		return
	end
	local _, uses = string.gsub(text, "%f[%w_]" .. ev.word .. "%f[^%w_]", "")
	ev:reply(string.format("**%s** · line %d, column %d\n\n%d uses in this file", ev.word,
		ev.position.line + 1, ev.position.character + 1, uses))
end)
