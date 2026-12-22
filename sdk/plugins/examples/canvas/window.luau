--!strict
-- `aiden` is a global in every plugin context; no require is needed.
-- Translations in `locales/*.toml` load automatically for `aiden.i18n.t(...)`.

local t = aiden.i18n.t
local last_ms: number? = nil

local function status_text(): string
	if last_ms == nil then
		return t("dashboard.not_refreshed")
	end
	return t("dashboard.refreshed_at", { ms = aiden.i18n.number(math.floor(last_ms)) })
end

local function dashboard()
	return aiden.ui.col({
		aiden.ui.node("text", { key = "status", text = status_text() }),
		aiden.ui.node("badge", {
			key = "refresh", text = t("dashboard.refresh"), actions = { click = "refresh" },
		}),
	})
end

local function register_command()
	aiden.command({
		id = "open",
		title = t("dashboard.open_command"),
		icon = "sparkle",
		run = function(cx)
			-- Find a surviving canvas after a reload instead of opening another.
			for _, canvas in cx.canvas:list() do
				if canvas.owner == aiden.plugin.id then
					cx.layout:focus(canvas.pane)
					return
				end
			end
			local pane, err = cx.canvas:open({
				title = t("dashboard.title"),
				about = t("dashboard.about"),
				view = dashboard(),
				how = "beside",
				focus = false,
			})
			if not pane then
				cx:toast("error", t("dashboard.open_failed"), err)
			end
		end,
	})
end

register_command()

aiden.on("canvas_action", function(ev, cx)
	if ev.act ~= "refresh" then
		return false
	end
	last_ms = aiden.now()
	cx.canvas:set(ev.pane, { set = {
		status = aiden.ui.node("text", { key = "status", text = status_text() }),
	} })
	return true
end)

aiden.on("locale", function(_ev, cx)
	register_command()
	for _, canvas in cx.canvas:list() do
		if canvas.owner == aiden.plugin.id then
			cx.canvas:set(canvas.pane, { view = dashboard() })
		end
	end
end)
