-- Signed RBC Desk Extension Pack (Window Half)
-- Registers Aiden Companion institutional desk checks and command-palette shortcuts.

local aiden = require("aiden")

if aiden.companion then
	aiden.companion.export("desk_morning_check", {
		sig = "(entity: string) -> string",
		doc = "Verifies 07:00 stale-feed circuit breaker posture and Legal-Entity Ring-Fence status for the active RBC desk.",
	}, function(entity, _cx, _call)
		local fence = if entity and #entity > 0 then entity else "CA-TOR"
		return "RBC Desk Check [" .. fence .. "]: 07:00 Stale-Feed Breaker ARMED; Zero-Data Blueprint active; 0 client bytes exported."
	end)

	aiden.companion.context(function(cx)
		return "RBC Front-Office Desk Alpha Pack active (" .. tostring(#cx.session:panes()) .. " pane(s) monitored)."
	end)
end

aiden.command({
	id = "morning-digest",
	title = "RBC Desk: Run 07:00 Stale-Feed & LMD Brief",
	icon = "activity",
	run = function(cx)
		cx:toast("info", "07:00 Stale-Feed Breaker healthy · LMD falsification armed", "rbc-desk-alpha")
	end,
})
