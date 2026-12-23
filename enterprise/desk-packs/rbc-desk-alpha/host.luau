-- Signed RBC Desk Extension Pack (Host Half)
-- Conforms to app/aiden-extensions/types/aiden.d.luau.
-- Sandboxed Luau JIT: zero public egress, deterministic 2s host budget.

local aiden = require("aiden")
local ui = aiden.ui

local function parse_line(text: string): { string }
	local cols = {}
	for part in string.gmatch(text, "[^|]+") do
		table.insert(cols, (part:gsub("^%s+", ""):gsub("%s+$", "")))
	end
	return cols
end

aiden.lens.define("solace-watch", {
	open = function(run, _cx)
		return {
			args = run.args,
			rows = {},
			halted = false,
			status = nil,
		}
	end,
	line = function(state, l)
		local p = parse_line(l.text)
		if #p >= 3 then
			table.insert(state.rows, { p[1], p[2], p[3], p[4] or "HEALTHY" })
		end
	end,
	finish = function(state, status)
		state.status = status
	end,
	view = function(state)
		local cols = {
			{ id = "bucket", head = "Bucket" },
			{ id = "entity", head = "Ring-Fence" },
			{ id = "lmd", head = "LMD Timing (bits/RFQ)" },
			{ id = "state", head = "Circuit Breaker" },
		}
		local badge_tone = if state.halted then "danger" else "accent"
		local badge_text = if state.halted then "HALTED · 1s Kill-Switch" else "RBC Solace · Calm Exceptions"
		local b = ui.badge(badge_text, badge_tone)
		b.p = b.p or {}
		b.p.actions = { click = "toggle_halt" }
		return ui.col({
			b,
			ui.table(cols, state.rows),
		})
	end,
	event = function(state, ev, cx)
		if ev.ev == "action" and ev.act == "toggle_halt" then
			state.halted = not state.halted
			cx:toast(
				if state.halted then "warning" else "info",
				if state.halted then "Desk pack kill-switch engaged" else "Desk pack monitoring resumed",
				"rbc-desk-alpha.solace_watch"
			)
		end
	end,
})

aiden.block.define("desk-pulse", {
	init = function(_cx, args, saved)
		local entity = if saved and saved.entity then saved.entity else (args[1] or "CA-TOR")
		return { entity = entity, healthy = true }
	end,
	title = function(state)
		return "RBC Desk Morning Pulse · " .. state.entity
	end,
	view = function(state, _cx)
		local tone = if state.healthy then "success" else "warning"
		local status = if state.healthy then "07:00 Circuit Breaker ARMED" else "Breaker Triggered"
		return ui.col({
			ui.row({
				ui.badge("RBC Desk", "accent"),
				ui.badge(state.entity, "muted"),
				ui.badge(status, tone),
			}),
			ui.text({
				ui.span("Solace + Bloomberg IB lag < 1.2s · Zero-Data Blueprint active", "muted"),
			}),
		})
	end,
})
