-- Aiden's board block: filtering, selection, cursor stepping, inline editing,
-- details/subtasks/notes/due-date formatting, and command routing in Luau over
-- the unified `board` capability (`ui.cap`). One responsive DOM serves every
-- width via `board.css` (`container: board`).

local kit = aiden.kit

local LOOK = table.freeze({
	icon = "bd-i ico",
	caption = "",
	inline = true,
	seg = "seg-btn",
	tab = "bd-lchip",
	chipX = "bd-chip-x",
})
local EMPTY = table.freeze({ ring = "bd-ring", title = "bd-empty-t", body = "bd-empty-s", actions = "bd-empty-acts" })
local FAILED = table.freeze({ ring = "bd-ring bad", title = "bd-empty-t", body = "bd-state-err", actions = "bd-empty-acts" })
local CARD_MOTION = table.freeze({ flip = 240 })
local SUB_MOTION = table.freeze({ flip = 200 })
local CARD_SWIPE = table.freeze({ right = "done", left = "delete", reveal = table.freeze({ left = 144 }), commit = 0.5 })
local SUB_SWIPE = table.freeze({ left = "delete", commit = 0.5 })
local CHIP_ICON = table.freeze({ due = "clock", subs = "list-checks", notes = "note" })
local MONTHS = table.freeze({ "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec" })

local view = kit.view()
local props: any = nil
local snap: any = nil
local L: any = nil
local scope: any = nil
local editKey: string? = nil
local titleKey: string? = nil
local lastMirrorJson = ""
local pendingCalls: { [any]: (boolean, any) -> () } = {}

-- Board UI state owned here (survives snapshot reloads; synced to host mirror).
local st = {
	cursor = nil :: number?,
	lane = 0, -- 0-based lane index
	filter = "",
	edit = nil :: any, -- { kind = "card"|"new"|"lane"|"new_lane", card?, lane?, at? }
	draft = "",
	details = nil :: number?,
	moving = nil :: number?,
	folded = {} :: { [number]: boolean },
	onscreen = nil :: number?,
	fields = 0,
	titleSource = false,
}

-- Computed per render from `snap`, `props`, and `st`.
local visible: { { lane: any, cards: { any } } } = {}
local cardLookup: { [number]: { card: any, laneIdx: number, lane: any } } = {}
local laneLookup: { [number]: { idx: number, lane: any } } = {}

-- ------------------------------------------------------------------- json

local JSON_ESC = table.freeze({
	['"'] = '\\"',
	["\\"] = "\\\\",
	["\b"] = "\\b",
	["\f"] = "\\f",
	["\n"] = "\\n",
	["\r"] = "\\r",
	["\t"] = "\\t",
})

local function jsonStr(s: string): string
	return '"' .. string.gsub(s, '[%z\1-\31\\"]', function(ch)
		return JSON_ESC[ch] or string.format("\\u%04x", string.byte(ch))
	end) .. '"'
end

local function isArray(t: { [any]: any }): boolean
	local n = 0
	for k in pairs(t) do
		if type(k) ~= "number" or k < 1 or k % 1 ~= 0 then
			return false
		end
		n += 1
	end
	return n == #t
end

local function jsonEncode(val: any): string
	local ty = type(val)
	if val == nil then
		return "null"
	elseif ty == "boolean" or ty == "number" then
		return tostring(val)
	elseif ty == "string" then
		return jsonStr(val)
	elseif ty == "table" then
		local out = {}
		if isArray(val) then
			for i = 1, #val do
				out[i] = jsonEncode(val[i])
			end
			return "[" .. table.concat(out, ",") .. "]"
		end
		for k, v in pairs(val) do
			if v ~= nil then
				table.insert(out, jsonStr(tostring(k)) .. ":" .. jsonEncode(v))
			end
		end
		return "{" .. table.concat(out, ",") .. "}"
	end
	return "null"
end

local function jsonDecode(src: string): any
	local pos = 1
	local len = #src
	local parseVal

	local function skipWs()
		local _, nxt = string.find(src, "^[ \t\r\n]+", pos)
		if nxt then
			pos = nxt + 1
		end
	end

	local function parseString(): string
		pos += 1
		local chunks = {}
		while pos <= len do
			local ch = string.sub(src, pos, pos)
			if ch == '"' then
				pos += 1
				return table.concat(chunks)
			elseif ch == "\\" then
				pos += 1
				local esc = string.sub(src, pos, pos)
				pos += 1
				if esc == '"' or esc == "\\" or esc == "/" then
					table.insert(chunks, esc)
				elseif esc == "n" then
					table.insert(chunks, "\n")
				elseif esc == "r" then
					table.insert(chunks, "\r")
				elseif esc == "t" then
					table.insert(chunks, "\t")
				elseif esc == "b" then
					table.insert(chunks, "\b")
				elseif esc == "f" then
					table.insert(chunks, "\f")
				elseif esc == "u" then
					local hex = string.sub(src, pos, pos + 3)
					pos += 4
					local code = tonumber(hex, 16)
					if code then
						table.insert(chunks, utf8.char(code))
					end
				end
			else
				local nxt = string.find(src, '[\\"]', pos)
				if not nxt then
					table.insert(chunks, string.sub(src, pos))
					pos = len + 1
					break
				end
				if nxt > pos then
					table.insert(chunks, string.sub(src, pos, nxt - 1))
				end
				pos = nxt
			end
		end
		return table.concat(chunks)
	end

	local function parseObj()
		pos += 1
		local obj = {}
		skipWs()
		if string.sub(src, pos, pos) == "}" then
			pos += 1
			return obj
		end
		while pos <= len do
			skipWs()
			local k = parseString()
			skipWs()
			if string.sub(src, pos, pos) == ":" then
				pos += 1
			end
			obj[k] = parseVal()
			skipWs()
			local ch = string.sub(src, pos, pos)
			if ch == "," then
				pos += 1
			elseif ch == "}" then
				pos += 1
				break
			else
				break
			end
		end
		return obj
	end

	local function parseArr()
		pos += 1
		local arr = {}
		skipWs()
		if string.sub(src, pos, pos) == "]" then
			pos += 1
			return arr
		end
		while pos <= len do
			table.insert(arr, parseVal())
			skipWs()
			local ch = string.sub(src, pos, pos)
			if ch == "," then
				pos += 1
			elseif ch == "]" then
				pos += 1
				break
			else
				break
			end
		end
		return arr
	end

	parseVal = function()
		skipWs()
		local ch = string.sub(src, pos, pos)
		if ch == "{" then
			return parseObj()
		elseif ch == "[" then
			return parseArr()
		elseif ch == '"' then
			return parseString()
		elseif ch == "t" then
			pos += 4
			return true
		elseif ch == "f" then
			pos += 5
			return false
		elseif ch == "n" then
			pos += 4
			return nil
		else
			local s, e = string.find(src, "^%-?%d+%.?%d*[eE]?[%+%-]?%d*", pos)
			if s and e then
				pos = e + 1
				return tonumber(string.sub(src, s, e))
			end
		end
		return nil
	end

	local ok, res = pcall(parseVal)
	return if ok then res else nil
end

-- ------------------------------------------------------------------- dates

local function daysFromCivil(y: number, m: number, d: number): number
	local yr = y - (if m <= 2 then 1 else 0)
	local era = math.floor(yr / 400)
	local yoe = yr - era * 400
	local doy = math.floor((153 * (m + (if m > 2 then -3 else 9)) + 2) / 5) + d - 1
	local doe = yoe * 365 + math.floor(yoe / 4) - math.floor(yoe / 100) + doy
	return era * 146097 + doe - 719468
end

local function civilFromDays(z: number): (number, number, number)
	local zz = z + 719468
	local era = math.floor(zz / 146097)
	local doe = zz - era * 146097
	local yoe = math.floor((doe - math.floor(doe / 1460) + math.floor(doe / 36524) - math.floor(doe / 146096)) / 365)
	local yr = yoe + era * 400
	local doy = doe - (365 * yoe + math.floor(yoe / 4) - math.floor(yoe / 100))
	local mp = math.floor((5 * doy + 2) / 153)
	local d = doy - math.floor((153 * mp + 2) / 5) + 1
	local m = mp + (if mp < 10 then 3 else -9)
	return yr + (if m <= 2 then 1 else 0), m, d
end

local function parseDateStr(s: string): (number?, number?, number?)
	local ys, ms, ds = string.match(s, "^(%d+)%-(%d+)%-(%d+)$")
	if not ys then
		return nil, nil, nil
	end
	return tonumber(ys), tonumber(ms), tonumber(ds)
end

local function formatDate(y: number, m: number, d: number): string
	return string.format("%04d-%02d-%02d", y, m, d)
end

local function addDaysToToday(days: number): string
	local t = (snap and snap.today) or (props and props.today) or { year = 2026, month = 1, day = 1 }
	local z = daysFromCivil(t.year, t.month, t.day) + days
	local y, m, d = civilFromDays(z)
	return formatDate(y, m, d)
end

local function dueDiff(dueStr: string): number?
	local y, m, d = parseDateStr(dueStr)
	if not y or not m or not d then
		return nil
	end
	local t = (snap and snap.today) or (props and props.today)
	if not t then
		return nil
	end
	return daysFromCivil(y, m, d) - daysFromCivil(t.year, t.month, t.day)
end

local function dueLabel(dueStr: string): (string, number)
	local y, m, d = parseDateStr(dueStr)
	if not y or not m or not d then
		return dueStr, 0
	end
	local t = (snap and snap.today) or (props and props.today) or { year = y, month = m, day = d }
	local diff = daysFromCivil(y, m, d) - daysFromCivil(t.year, t.month, t.day)
	if diff == 0 then
		return L.today, 0
	elseif diff == 1 then
		return L.tomorrow, 1
	elseif diff == -1 then
		return L.yesterday or "Yesterday", -1
	end
	local month = MONTHS[math.clamp(m, 1, 12)]
	if y == t.year then
		return month .. " " .. tostring(d), diff
	end
	return month .. " " .. tostring(d) .. ", " .. tostring(y), diff
end

-- ------------------------------------------------------------------- notes / subtasks

local function splitLines(s: string): { string }
	local lines = {}
	if s == "" then
		return lines
	end
	local start = 1
	while true do
		local nl = string.find(s, "\n", start, true)
		if not nl then
			local tail = string.sub(s, start)
			if tail ~= "" then
				table.insert(lines, tail)
			end
			break
		end
		local line = string.sub(s, start, nl - 1)
		if string.sub(line, -1) == "\r" then
			line = string.sub(line, 1, -2)
		end
		table.insert(lines, line)
		start = nl + 1
	end
	return lines
end

local function isTaskLine(line: string): boolean
	local trimmed = string.match(line, "^%s*(.*)$") or ""
	local rest = nil
	local first = string.sub(trimmed, 1, 1)
	if first == "-" or first == "*" or first == "+" then
		rest = string.sub(trimmed, 2)
	else
		local digits, sep, tail = string.match(trimmed, "^(%d+)([%.%)])(.*)$")
		if digits and #digits <= 9 then
			rest = tail
		end
	end
	if not rest or not string.match(rest, "^[ \t]") then
		return false
	end
	local afterSpace = string.match(rest, "^[ \t]*(.*)$") or ""
	if string.sub(afterSpace, 1, 1) ~= "[" then
		return false
	end
	local mark = string.sub(afterSpace, 2, 2)
	if mark == "" or mark == "]" then
		return false
	end
	if string.sub(afterSpace, 3, 3) ~= "]" then
		return false
	end
	local afterClose = string.sub(afterSpace, 4)
	return afterClose == "" or string.sub(afterClose, 1, 1) == " "
end

local function taskLineIndices(notes: string): ({ string }, { number })
	local lines = splitLines(notes)
	local fence: string? = nil
	local out = {}
	for i, line in lines do
		local t = string.match(line, "^%s*(.*)$") or ""
		if fence then
			if string.sub(t, 1, #fence) == fence then
				fence = nil
			end
		elseif string.sub(t, 1, 3) == "```" then
			fence = "```"
		elseif string.sub(t, 1, 3) == "~~~" then
			fence = "~~~"
		elseif isTaskLine(line) then
			table.insert(out, i)
		end
	end
	return lines, out
end

local function notesProse(notes: string): string
	local lines, tasks = taskLineIndices(notes)
	local taskSet = {}
	for _, idx in tasks do
		taskSet[idx] = true
	end
	local kept = {}
	for i, line in lines do
		if not taskSet[i] then
			table.insert(kept, line)
		end
	end
	local joined = table.concat(kept, "\n")
	return (string.gsub(string.gsub(joined, "^\n+", ""), "\n+$", ""))
end

local function withProse(notes: string, text: string): string
	local trimmedText = string.gsub(string.gsub(text, "^\n+", ""), "\n+$", "")
	if notesProse(notes) == trimmedText then
		return notes
	end
	local lines, tasks = taskLineIndices(notes)
	local taskSet = {}
	for _, idx in tasks do
		taskSet[idx] = true
	end
	local out = {}
	for i, line in lines do
		if taskSet[i] then
			table.insert(out, line)
		end
	end
	if trimmedText ~= "" then
		if #out > 0 then
			table.insert(out, "")
		end
		table.insert(out, trimmedText)
	end
	return table.concat(out, "\n")
end

local function addTaskLine(notes: string, text: string): string
	local lines, tasks = taskLineIndices(notes)
	local at = if #tasks > 0 then tasks[#tasks] + 1 else 1
	table.insert(lines, at, "- [ ] " .. text)
	return table.concat(lines, "\n")
end

local function dropTaskLine(notes: string, n0: number): string?
	local lines, tasks = taskLineIndices(notes)
	local at = tasks[n0 + 1]
	if not at then
		return nil
	end
	table.remove(lines, at)
	return table.concat(lines, "\n")
end

local function moveTaskLine(notes: string, from0: number, to0: number): string?
	local lines, tasks = taskLineIndices(notes)
	if from0 == to0 or from0 < 0 or to0 < 0 or from0 >= #tasks or to0 >= #tasks then
		return nil
	end
	local line = table.remove(lines, tasks[from0 + 1])
	local restJoined = table.concat(lines, "\n")
	local _, restTasks = taskLineIndices(restJoined)
	local at = if to0 + 1 <= #restTasks then restTasks[to0 + 1] else (restTasks[#restTasks] + 1)
	table.insert(lines, at, line)
	return table.concat(lines, "\n")
end

-- ------------------------------------------------------------------- presentation helpers

local function untitled(): string
	return (L and L.tasks) or L.untitled
end

local function plainTitle(c: any): string
	local parts = {}
	for _, s in c.spans do
		table.insert(parts, s.s)
	end
	return table.concat(parts)
end

local function bareTitle(text: string): string
	-- Strip #tags and due metadata when editing plain card title on phone.
	local cleaned = string.gsub(text, "#[%w_/%-]+", function(tag)
		if string.match(string.sub(tag, 2), "^%d+$") then
			return tag
		end
		return ""
	end)
	cleaned = string.gsub(cleaned, "📅%s*%d%d%d%d%-%d%d%-%d%d", "")
	cleaned = string.gsub(cleaned, "@%b{}", "")
	cleaned = string.gsub(cleaned, "due:%s*%d%d%d%d%-%d%d%-%d%d", "")
	local words = {}
	for w in string.gmatch(cleaned, "%S+") do
		table.insert(words, w)
	end
	return table.concat(words, " ")
end

local function buildChips(c: any): { any }
	local out = {}
	for _, tag in c.tags do
		table.insert(out, {
			k = "t:" .. tag,
			kind = "tag",
			text = tag,
			title = string.gsub(L.tagTitle or "#__VAL__", "__VAL__", tag),
		})
	end
	if c.due then
		local lbl, left = dueLabel(c.due)
		table.insert(out, {
			k = "due",
			kind = "due",
			text = lbl,
			left = left,
			title = string.gsub(L.dueTitle or "Due __VAL__", "__VAL__", c.due),
		})
	end
	if #c.subs > 0 then
		local done = 0
		for _, s in c.subs do
			if s.done then
				done += 1
			end
		end
		local all = #c.subs
		local doneStr, allStr = tostring(done), tostring(all)
		local countText = string.gsub(string.gsub(L.subsCount or "__DONE__/__ALL__", "__DONE__", doneStr), "__ALL__", allStr)
		local subTitle = string.gsub(string.gsub(L.subsTitle or "__DONE__/__ALL__", "__DONE__", doneStr), "__ALL__", allStr)
		table.insert(out, {
			k = "subs",
			kind = "subs",
			text = countText,
			all = done == all,
			title = subTitle,
		})
	end
	if c.hasNotes then
		table.insert(out, {
			k = "notes",
			kind = "notes",
			text = "",
			title = L.hasNotes,
		})
	end
	return out
end

local function chipClass(c): string
	if c.kind == "tag" then
		return "bd-tag"
	elseif c.kind == "due" then
		local left = c.left or 0
		return if left < 0 then "bd-due late" elseif left == 0 then "bd-due today" elseif left <= 2 then "bd-due soon" else "bd-due"
	elseif c.kind == "subs" then
		return if c.all then "bd-subs all" else "bd-subs"
	end
	return "bd-notes"
end

-- ------------------------------------------------------------------- filter & selection

local function trim(s: string): string
	return (string.match(s, "^%s*(.-)%s*$")) or ""
end

local function cardMatches(c: any, query: string): boolean
	local q = trim(query)
	if q == "" then
		return true
	end
	local lowerHaystack: string? = nil
	local lowerTags: { string }? = nil
	for word in string.gmatch(q, "%S+") do
		local tagBody = if string.sub(word, 1, 1) == "#" then string.sub(word, 2) else nil
		if tagBody and string.match(tagBody, "[^%d]") then
			local needle = string.lower(tagBody)
			if not lowerTags then
				lowerTags = {}
				for _, t in c.tags do
					table.insert(lowerTags, string.lower(t))
				end
			end
			local matched = false
			for _, t in lowerTags do
				if string.sub(t, 1, #needle) == needle then
					matched = true
					break
				end
			end
			if not matched then
				return false
			end
		else
			if not lowerHaystack then
				local notes = c.notes or ""
				lowerHaystack = string.lower(c.text .. (if notes ~= "" then "\n" .. notes else ""))
			end
			if not string.find(lowerHaystack :: string, string.lower(word), 1, true) then
				return false
			end
		end
	end
	return true
end

local function shownAt(cardId: number): (number?, number?)
	for l, v in visible do
		for i, c in v.cards do
			if c.id == cardId then
				return l, i
			end
		end
	end
	return nil, nil
end

local function shownLaneCount(laneIdx0: number): number
	local v = visible[laneIdx0 + 1]
	return if v then #v.cards else 0
end

local function slotIndex(laneIdx1: number, slot0: number, excludeCardId: number?): number
	local lane = snap.lanes[laneIdx1]
	if not lane then
		return 1
	end
	local rest = {}
	for _, c in lane.cards do
		if c.id ~= excludeCardId then
			table.insert(rest, c.id)
		end
	end
	local shown = {}
	local vis = visible[laneIdx1]
	if vis then
		for _, c in vis.cards do
			if c.id ~= excludeCardId then
				table.insert(shown, c.id)
			end
		end
	end
	local function posInRest(id: number): number?
		for idx, rid in rest do
			if rid == id then
				return idx
			end
		end
		return nil
	end
	local nextId = shown[slot0 + 1]
	if nextId then
		return posInRest(nextId) or (#rest + 1)
	end
	local lastId = shown[#shown]
	if lastId then
		local p = posInRest(lastId)
		return if p then p + 1 else 1
	end
	return 1
end

local function recompute()
	visible = {}
	cardLookup = {}
	laneLookup = {}
	if not snap or not snap.lanes then
		return
	end
	local hideDone = props and props.hideDone == true
	for l, lane in snap.lanes do
		laneLookup[lane.id] = { idx = l, lane = lane }
		local cards = {}
		for _, c in lane.cards do
			cardLookup[c.id] = { card = c, laneIdx = l, lane = lane }
			if not (hideDone and c.done) and cardMatches(c, st.filter) then
				table.insert(cards, c)
			end
		end
		table.insert(visible, { lane = lane, cards = cards })
	end
	local lanesN = #snap.lanes
	st.lane = math.clamp(st.lane, 0, math.max(0, lanesN - 1))
	for id in pairs(st.folded) do
		if not laneLookup[id] then
			st.folded[id] = nil
		end
	end
	if st.details and not cardLookup[st.details] then
		st.details = nil
	end
	if st.moving and not cardLookup[st.moving] then
		st.moving = nil
	end
	if st.onscreen and not laneLookup[st.onscreen] then
		st.onscreen = nil
	end
	if st.edit then
		if st.edit.kind == "card" and not cardLookup[st.edit.card] then
			st.edit = nil
			st.draft = ""
		elseif (st.edit.kind == "lane" or st.edit.kind == "new") and not laneLookup[st.edit.lane] then
			st.edit = nil
			st.draft = ""
		end
	end
	if st.cursor then
		local l, _ = shownAt(st.cursor)
		if l then
			st.lane = l - 1
		else
			local entry = cardLookup[st.cursor]
			local targetLane = if entry then entry.laneIdx else (st.lane + 1)
			targetLane = math.clamp(targetLane, 1, math.max(1, lanesN))
			st.lane = math.max(0, targetLane - 1)
			local lane = snap.lanes[targetLane]
			local vis = visible[targetLane]
			local near: number? = nil
			if lane and vis then
				local shownSet = {}
				for _, c in vis.cards do
					shownSet[c.id] = true
				end
				local at = 1
				for i, c in lane.cards do
					if c.id == st.cursor then
						at = i
						break
					end
				end
				for i = math.min(at, #lane.cards + 1), #lane.cards do
					if lane.cards[i] and shownSet[lane.cards[i].id] then
						near = lane.cards[i].id
						break
					end
				end
				if not near then
					for i = math.min(at - 1, #lane.cards), 1, -1 do
						if shownSet[lane.cards[i].id] then
							near = lane.cards[i].id
							break
						end
					end
				end
			end
			st.cursor = near
		end
	end
end

-- ------------------------------------------------------------------- host sync & capability

local function syncMirror(ui)
	local folded = {}
	for id in pairs(st.folded) do
		table.insert(folded, id)
	end
	table.sort(folded)
	local shown = {}
	for _, v in visible do
		local ids = {}
		for _, c in v.cards do
			table.insert(ids, c.id)
		end
		table.insert(shown, ids)
	end
	local payload = {
		cursor = st.cursor,
		lane = st.lane,
		filter = st.filter,
		editing = if st.edit then st.edit.kind else nil,
		editCard = if st.edit then st.edit.card else nil,
		editLane = if st.edit then st.edit.lane else nil,
		editAt = if st.edit then st.edit.at else nil,
		draft = if st.edit then st.draft else nil,
		details = st.details,
		moving = st.moving,
		folded = folded,
		onscreen = st.onscreen,
		shown = shown,
		canUndo = if snap then snap.canUndo == true else false,
		canRedo = if snap then snap.canRedo == true else false,
	}
	local encoded = jsonEncode(payload)
	if encoded ~= lastMirrorJson then
		lastMirrorJson = encoded
		ui.publish.ui(encoded)
	end
end

local function fetchSnapshot(ui)
	if not props or props.phase ~= "ready" or not props.pane then
		return
	end
	local s = ui.cap.request("board", "snapshot", { pane = props.pane })
	if type(s) == "table" and s.lanes then
		snap = s
	end
end

local function capCall(ui, op: string, args: { [string]: any }?, cb: ((boolean, any) -> ())?)
	if not props or not props.pane or not snap then
		return
	end
	local body: { [string]: any } = args or {}
	body.pane = props.pane
	body.generation = snap.generation
	local ticket = ui.cap.call("board", op, body)
	if ticket and cb then
		pendingCalls[ticket] = cb
	end
end

local function sendEffect(ui, op: string, val: any?)
	local value = if type(val) == "table" then jsonEncode(val) elseif val == nil then "" else tostring(val)
	-- A completed edit can restore focus, reveal the card and give feedback
	-- on its reply turn. Window commands still require the original event.
	local publish = ui.publish[op]
	if publish then
		publish(value)
	else
		ui.send("board", op, value)
	end
end

local function relayAct(ui, op: string, extra: { [string]: any }?)
	local body = extra or {}
	body.act = op
	ui.send("board", "act", jsonEncode(body))
end

local function isList(): boolean
	return props and (props.phone == true or props.view == "list")
end

-- ------------------------------------------------------------------- actions

local renderNow

local function selectCard(ui, cardId: number?, laneIdx0: number)
	st.cursor = cardId
	st.lane = laneIdx0
	sendEffect(ui, "reveal", "1")
	renderNow(ui)
end

local function stepCursor(ui, delta: number)
	local flat = {}
	if isList() then
		for l, v in visible do
			if not st.folded[v.lane.id] then
				for _, c in v.cards do
					table.insert(flat, { l - 1, c.id })
				end
			end
		end
	else
		local v = visible[st.lane + 1]
		if v then
			for _, c in v.cards do
				table.insert(flat, { st.lane, c.id })
			end
		end
	end
	if #flat == 0 then
		return
	end
	local at: number? = nil
	if st.cursor then
		for i, item in flat do
			if item[2] == st.cursor then
				at = i
				break
			end
		end
	end
	local to = if at then math.clamp(at + delta, 1, #flat) elseif delta < 0 then #flat else 1
	selectCard(ui, flat[to][2], flat[to][1])
end

local function stepLane(ui, delta: number)
	local lanesN = if snap then #snap.lanes else 0
	if lanesN == 0 then
		return
	end
	local _, curIdx = if st.cursor then shownAt(st.cursor) else nil, nil
	local index = (curIdx or 1)
	local to = math.clamp(st.lane + delta, 0, lanesN - 1)
	if to == st.lane and st.cursor then
		return
	end
	local lane = snap.lanes[to + 1]
	local folded = lane and st.folded[lane.id]
	local vis = visible[to + 1]
	local cardId: number? = nil
	if vis and not folded and #vis.cards > 0 then
		cardId = vis.cards[math.min(index, #vis.cards)].id
	end
	selectCard(ui, cardId, to)
end

local function edgeCursor(ui, last: boolean)
	local foundCard: number? = nil
	local foundLane: number? = nil
	if isList() then
		local start = if last then #visible else 1
		local stop = if last then 1 else #visible
		local inc = if last then -1 else 1
		for l = start, stop, inc do
			local v = visible[l]
			if v and not st.folded[v.lane.id] and #v.cards > 0 then
				foundCard = v.cards[if last then #v.cards else 1].id
				foundLane = l - 1
				break
			end
		end
	else
		local v = visible[st.lane + 1]
		if v and #v.cards > 0 then
			foundCard = v.cards[if last then #v.cards else 1].id
			foundLane = st.lane
		end
	end
	if foundCard and foundLane ~= nil then
		selectCard(ui, foundCard, foundLane)
	end
end

local function toggleCard(ui, cardId: number)
	local entry = cardLookup[cardId]
	if not entry then
		return
	end
	local done = not entry.card.done
	local placeL, placeI = shownAt(cardId)
	local nextNeighbor: number? = nil
	if placeL and placeI then
		local cards = visible[placeL].cards
		if cards[placeI + 1] then
			nextNeighbor = cards[placeI + 1].id
		elseif placeI > 1 then
			nextNeighbor = cards[placeI - 1].id
		end
	end
	local selected = st.cursor == cardId
	capCall(ui, "check", { card = cardId, done = done }, function(ok)
		if not ok then
			return
		end
		if done then
			sendEffect(ui, "haptic", "success")
		end
		fetchSnapshot(ui)
		recompute()
		if placeL and selected then
			local nowEntry = cardLookup[cardId]
			if not nowEntry or nowEntry.laneIdx ~= placeL then
				st.cursor = nextNeighbor
				st.lane = placeL - 1
				sendEffect(ui, "reveal", "1")
			end
		end
		renderNow(ui)
	end)
end

local function moveTo(ui, cardId: number, toLaneIdx0: number, slot0: number)
	local lane = snap and snap.lanes[toLaneIdx0 + 1]
	if not lane then
		return
	end
	local pos1 = slotIndex(toLaneIdx0 + 1, slot0, cardId)
	capCall(ui, "move", { card = cardId, lane = lane.id, position = pos1 }, function(ok)
		if not ok then
			return
		end
		fetchSnapshot(ui)
		recompute()
		st.cursor = cardId
		st.lane = toLaneIdx0
		sendEffect(ui, "reveal", "1")
		renderNow(ui)
	end)
end

local function shiftCard(ui, dir: string)
	if not st.cursor then
		return
	end
	local lane1, at1 = shownAt(st.cursor)
	if not lane1 or not at1 then
		return
	end
	local lanesN = #snap.lanes
	local len = #visible[lane1].cards
	local list = isList()
	local toLane0: number? = nil
	local slot0 = 0
	if dir == "up" and at1 > 1 then
		toLane0, slot0 = lane1 - 1, at1 - 2
	elseif dir == "down" and at1 < len then
		toLane0, slot0 = lane1 - 1, at1
	elseif dir == "up" and list and lane1 > 1 then
		toLane0, slot0 = lane1 - 2, 1000000
	elseif dir == "down" and list and lane1 < lanesN then
		toLane0, slot0 = lane1, 0
	elseif dir == "left" and lane1 > 1 then
		toLane0, slot0 = lane1 - 2, at1 - 1
	elseif dir == "right" and lane1 < lanesN then
		toLane0, slot0 = lane1, at1 - 1
	end
	if toLane0 ~= nil then
		moveTo(ui, st.cursor, toLane0, slot0)
	end
end

local function deleteCard(ui, cardId: number)
	local entry = cardLookup[cardId]
	if not entry then
		return
	end
	local deletedText = entry.card.text
	local placeL, placeI = shownAt(cardId)
	local nextNeighbor: number? = nil
	local nextLane = st.lane
	if placeL and placeI then
		local cards = visible[placeL].cards
		if cards[placeI + 1] then
			nextNeighbor = cards[placeI + 1].id
		elseif placeI > 1 then
			nextNeighbor = cards[placeI - 1].id
		end
		nextLane = placeL - 1
	end
	local selected = st.cursor == cardId
	capCall(ui, "remove", { card = cardId }, function(ok)
		if not ok then
			return
		end
		if selected then
			st.cursor = nextNeighbor
			st.lane = nextLane
			sendEffect(ui, "reveal", "1")
		end
		if st.details == cardId then
			st.details = nil
		end
		if st.moving == cardId then
			st.moving = nil
		end
		sendEffect(ui, "haptic", "medium")
		sendEffect(ui, "undo-toast", { kind = "card", sub = deletedText })
		fetchSnapshot(ui)
		renderNow(ui)
	end)
end

local function startEdit(ui, edit: any, draftText: string)
	st.edit = edit
	st.draft = draftText
	renderNow(ui)
end

local function editCard(ui, cardId: number)
	local entry = cardLookup[cardId]
	if not entry then
		return
	end
	st.cursor = cardId
	st.lane = entry.laneIdx - 1
	startEdit(ui, { kind = "card", card = cardId }, entry.card.text)
end

local function addCardInLane(ui, laneId: number, top: boolean)
	local info = laneLookup[laneId]
	if not info then
		return
	end
	local at0 = if top then 0 else shownLaneCount(info.idx - 1)
	st.lane = info.idx - 1
	startEdit(ui, { kind = "new", lane = laneId, at = at0 }, "")
end

local function commitEdit(ui, text: string, nextEdit: boolean)
	local edit = st.edit
	if not edit then
		return
	end
	st.edit = nil
	st.draft = ""
	editKey = nil
	local trimmed = trim(text)
	if trimmed == "" then
		sendEffect(ui, "refocus", "1")
		renderNow(ui)
		return
	end
	if edit.kind == "card" then
		capCall(ui, "edit", { card = edit.card, text = trimmed }, function()
			sendEffect(ui, "refocus", "1")
			fetchSnapshot(ui)
			renderNow(ui)
		end)
	elseif edit.kind == "new" then
		local info = laneLookup[edit.lane]
		local pos1 = if info then slotIndex(info.idx, edit.at, nil) else 1
		capCall(ui, "add", { lane = edit.lane, text = trimmed, position = pos1 }, function(ok, cardId)
			if ok and type(cardId) == "number" then
				fetchSnapshot(ui)
				recompute()
				st.cursor = cardId
				local linfo = laneLookup[edit.lane]
				st.lane = if linfo then linfo.idx - 1 else st.lane
				sendEffect(ui, "reveal", "1")
				if nextEdit then
					st.edit = { kind = "new", lane = edit.lane, at = edit.at + 1 }
					st.draft = ""
				else
					sendEffect(ui, "refocus", "1")
				end
				renderNow(ui)
			end
		end)
	elseif edit.kind == "lane" then
		capCall(ui, "rename_lane", { lane = edit.lane, title = trimmed }, function()
			sendEffect(ui, "refocus", "1")
			fetchSnapshot(ui)
			renderNow(ui)
		end)
	elseif edit.kind == "new_lane" then
		capCall(ui, "add_lane", { title = trimmed, position = edit.at + 1 }, function(ok, laneId)
			if ok and type(laneId) == "number" then
				fetchSnapshot(ui)
				recompute()
				st.cursor = nil
				local linfo = laneLookup[laneId]
				st.lane = if linfo then linfo.idx - 1 else edit.at
				if nextEdit then
					st.edit = { kind = "new", lane = laneId, at = 0 }
					st.draft = ""
				else
					sendEffect(ui, "refocus", "1")
				end
				renderNow(ui)
			end
		end)
	end
end

local function cancelEdit(ui)
	st.edit = nil
	st.draft = ""
	editKey = nil
	sendEffect(ui, "refocus", "1")
	renderNow(ui)
end

local function openDetails(ui, cardId: number)
	if not cardLookup[cardId] then
		return
	end
	st.cursor = cardId
	st.lane = cardLookup[cardId].laneIdx - 1
	st.details = cardId
	st.titleSource = false
	renderNow(ui)
end

local function closeDetails(ui)
	if st.details ~= nil then
		st.details = nil
		st.titleSource = false
		sendEffect(ui, "refocus", "1")
		renderNow(ui)
	end
end

-- A lane dragged from index `from0` to `to0` (0-based, after the move).
local function dropLane(ui, from0: number, to0: number)
	local lane = snap and snap.lanes[from0 + 1]
	if not lane or to0 == from0 then
		return
	end
	capCall(ui, "move_lane", { lane = lane.id, position = to0 + 1 }, function(ok)
		if ok then
			st.lane = to0
			fetchSnapshot(ui)
			renderNow(ui)
		end
	end)
end

local function moveLaneDelta(ui, delta: number)
	if not snap or #snap.lanes == 0 then
		return
	end
	dropLane(ui, st.lane, math.clamp(st.lane + delta, 0, #snap.lanes - 1))
end

local function deleteLane(ui, laneIdx0: number)
	local lane = snap and snap.lanes[laneIdx0 + 1]
	if not lane then
		return
	end
	local titleStr = lane.title or untitled()
	local count = #lane.cards
	capCall(ui, "remove_lane", { lane = lane.id }, function(ok)
		if not ok then
			return
		end
		st.cursor = nil
		sendEffect(ui, "undo-toast", {
			kind = "lane",
			sub = titleStr .. " · " .. tostring(count) .. " card" .. (if count == 1 then "" else "s"),
		})
		fetchSnapshot(ui)
		renderNow(ui)
	end)
end

local function foldLane(ui, laneId: number)
	local info = laneLookup[laneId]
	if not info then
		return
	end
	if st.folded[laneId] then
		st.folded[laneId] = nil
	else
		st.folded[laneId] = true
		if st.cursor and cardLookup[st.cursor] and cardLookup[st.cursor].lane.id == laneId then
			st.cursor = nil
		end
	end
	st.lane = info.idx - 1
	renderNow(ui)
end

local function clearAction(ui)
	if st.moving then
		st.moving = nil
		sendEffect(ui, "refocus", "1")
		renderNow(ui)
	elseif st.details then
		closeDetails(ui)
	elseif st.filter ~= "" then
		st.filter = ""
		sendEffect(ui, "refocus", "1")
		renderNow(ui)
	elseif st.cursor then
		st.cursor = nil
		sendEffect(ui, "refocus", "1")
		renderNow(ui)
	end
end

local function runChord(ui, chordId: string)
	if not snap and chordId ~= "open_markdown" and chordId ~= "switch_view" and chordId ~= "hide_done" then
		return
	end
	if chordId == "up" then
		stepCursor(ui, -1)
	elseif chordId == "down" then
		stepCursor(ui, 1)
	elseif chordId == "left" then
		stepLane(ui, -1)
	elseif chordId == "right" then
		stepLane(ui, 1)
	elseif chordId == "home" then
		edgeCursor(ui, false)
	elseif chordId == "end" then
		edgeCursor(ui, true)
	elseif chordId == "move_up" then
		shiftCard(ui, "up")
	elseif chordId == "move_down" then
		shiftCard(ui, "down")
	elseif chordId == "move_left" then
		shiftCard(ui, "left")
	elseif chordId == "move_right" then
		shiftCard(ui, "right")
	elseif chordId == "toggle" then
		if st.cursor then
			toggleCard(ui, st.cursor)
		end
	elseif chordId == "edit" then
		if st.cursor then
			editCard(ui, st.cursor)
		elseif snap and snap.lanes[st.lane + 1] then
			startEdit(ui, { kind = "new", lane = snap.lanes[st.lane + 1].id, at = 0 }, "")
		end
	elseif chordId == "new_below" or chordId == "new_above" then
		local below = chordId == "new_below"
		if #snap.lanes == 0 then
			startEdit(ui, { kind = "new_lane", at = 0 }, "")
			return
		end
		if st.cursor then
			local l1, i1 = shownAt(st.cursor)
			if l1 and i1 then
				local at0 = if below then i1 else (i1 - 1)
				startEdit(ui, { kind = "new", lane = snap.lanes[l1].id, at = at0 }, "")
				return
			end
		end
		local lane = snap.lanes[st.lane + 1]
		if lane then
			local at0 = if below then shownLaneCount(st.lane) else 0
			startEdit(ui, { kind = "new", lane = lane.id, at = at0 }, "")
		end
	elseif chordId == "delete" then
		if st.cursor then
			deleteCard(ui, st.cursor)
		end
	elseif chordId == "details" then
		if st.cursor then
			openDetails(ui, st.cursor)
		end
	elseif chordId == "undo" then
		capCall(ui, "undo", {}, function(ok)
			if ok then
				fetchSnapshot(ui)
				renderNow(ui)
			end
		end)
	elseif chordId == "redo" then
		capCall(ui, "redo", {}, function(ok)
			if ok then
				fetchSnapshot(ui)
				renderNow(ui)
			end
		end)
	elseif chordId == "switch_view" then
		local nextView = if props.view == "list" then "board" else "list"
		sendEffect(ui, "view", nextView)
		sendEffect(ui, "refocus", "1")
	elseif chordId == "hide_done" then
		sendEffect(ui, "hide-done", if props.hideDone then "0" else "1")
		sendEffect(ui, "refocus", "1")
	elseif chordId == "clear" then
		clearAction(ui)
	elseif chordId == "new_lane" then
		local at = if #snap.lanes == 0 then 0 else st.lane + 1
		startEdit(ui, { kind = "new_lane", at = at }, "")
	elseif chordId == "rename_lane" then
		local lane = snap.lanes[st.lane + 1]
		if lane then
			startEdit(ui, { kind = "lane", lane = lane.id }, lane.title or "")
		end
	elseif chordId == "move_lane_left" then
		moveLaneDelta(ui, -1)
	elseif chordId == "move_lane_right" then
		moveLaneDelta(ui, 1)
	elseif chordId == "delete_lane" then
		deleteLane(ui, st.lane)
	elseif chordId == "done_lane" then
		local lane = snap.lanes[st.lane + 1]
		if lane then
			capCall(ui, "complete_lane", { lane = lane.id, complete = not lane.complete }, function()
				fetchSnapshot(ui)
				renderNow(ui)
			end)
		end
	elseif chordId == "open_markdown" then
		sendEffect(ui, "open-markdown", "")
	end
end

local function setCardNotes(ui, cardId: number, typed: string)
	local entry = cardLookup[cardId]
	if not entry then
		return
	end
	local curNotes = entry.card.notes or ""
	local nextNotes = if props and props.phone then withProse(curNotes, typed) else typed
	local a = string.gsub(nextNotes, "%s+$", "")
	local b = string.gsub(curNotes, "%s+$", "")
	if a == b then
		return
	end
	capCall(ui, "notes", { card = cardId, notes = nextNotes }, function()
		fetchSnapshot(ui)
		renderNow(ui)
	end)
end

local function addCardTag(ui, cardId: number, typed: string)
	local entry = cardLookup[cardId]
	if not entry then
		return
	end
	local tag = trim(typed)
	tag = string.gsub(tag, "^#+", "")
	tag = string.gsub(tag, "%s+", "-")
	if tag == "" then
		return
	end
	local tags = {}
	for _, t in entry.card.tags do
		table.insert(tags, t)
		if t == tag then
			return
		end
	end
	table.insert(tags, tag)
	capCall(ui, "edit", { card = cardId, tags = tags }, function()
		fetchSnapshot(ui)
		renderNow(ui)
	end)
end

local function removeCardTag(ui, cardId: number, tag: string)
	local entry = cardLookup[cardId]
	if not entry then
		return
	end
	local tags = {}
	for _, t in entry.card.tags do
		if t ~= tag then
			table.insert(tags, t)
		end
	end
	capCall(ui, "edit", { card = cardId, tags = tags }, function()
		fetchSnapshot(ui)
		renderNow(ui)
	end)
end

local function setCardDue(ui, cardId: number, dueVal: any)
	capCall(ui, "edit", { card = cardId, due = dueVal }, function(ok)
		if ok then
			sendEffect(ui, "haptic", "selection")
			fetchSnapshot(ui)
			renderNow(ui)
		end
	end)
end

local function toggleSubtask(ui, cardId: number, index0: number)
	capCall(ui, "subtask", { card = cardId, index = index0 }, function(ok)
		if ok then
			sendEffect(ui, "haptic", "selection")
			fetchSnapshot(ui)
			renderNow(ui)
		end
	end)
end

local function addSubtask(ui, cardId: number, text: string)
	local entry = cardLookup[cardId]
	local t = trim(text)
	if not entry or t == "" then
		return
	end
	local nextNotes = addTaskLine(entry.card.notes or "", t)
	capCall(ui, "notes", { card = cardId, notes = nextNotes }, function()
		fetchSnapshot(ui)
		renderNow(ui)
	end)
end

local function dropSubtask(ui, cardId: number, index0: number)
	local entry = cardLookup[cardId]
	if not entry then
		return
	end
	local nextNotes = dropTaskLine(entry.card.notes or "", index0)
	if not nextNotes then
		return
	end
	capCall(ui, "notes", { card = cardId, notes = nextNotes }, function(ok)
		if ok then
			sendEffect(ui, "undo-toast", { kind = "subtask", sub = "" })
			fetchSnapshot(ui)
			renderNow(ui)
		end
	end)
end

local function moveSubtask(ui, cardId: number, from0: number, to0: number)
	local entry = cardLookup[cardId]
	if not entry then
		return
	end
	local nextNotes = moveTaskLine(entry.card.notes or "", from0, to0)
	if not nextNotes then
		return
	end
	capCall(ui, "notes", { card = cardId, notes = nextNotes }, function(ok)
		if ok then
			sendEffect(ui, "haptic", "selection")
			fetchSnapshot(ui)
			renderNow(ui)
		end
	end)
end

-- ------------------------------------------------------------------- UI parts

local function at(ev): string
	return tostring(ev.clientX or 0) .. "," .. tostring(ev.clientY or 0)
end

local function renderTitle(parent, c)
	local t = kit.el(parent, "t", "div", { class = if #c.spans == 0 then "bd-ct untitled" else "bd-ct" })
	if #c.spans == 0 then
		kit.el(t, "u", "span", { class = "", text = L.untitled })
		return
	end
	for i, s in c.spans do
		if s.t == "c" then
			kit.el(t, i, "code", { class = "", text = s.s })
		elseif s.t == "l" then
			kit.el(t, i, "span", { class = "bd-link", text = s.s, title = s.u })
		else
			kit.el(t, i, "span", { class = "", text = s.s })
		end
	end
end

local function renderChips(parent, list: { any }, removable: boolean)
	for _, c in list do
		local remove = nil
		if removable and c.kind == "tag" and st.details then
			local cardId = st.details
			local tag = c.text
			remove = function(u)
				removeCardTag(u, cardId, tag)
			end
		end
		kit.chip(parent, c.k, { class = "chip bd-chip " .. chipClass(c), title = c.title }, CHIP_ICON[c.kind], c.text, remove, L.remove)
	end
end

local function editorField(parent, key: string, label: string, initialText: string)
	local f = kit.field(parent, key, {
		class = "bd-edit",
		["aria-label"] = label,
		spellcheck = "true",
		value = initialText,
		debounce = 250,
		keys = { escape = "cancel" },
		on = {
			input = function(u, ev)
				if st.edit then
					st.draft = ev.value
					syncMirror(u)
				end
			end,
			submit = function(u, ev)
				commitEdit(u, ev.value, true)
			end,
			shortcut = function(u)
				cancelEdit(u)
			end,
			blur = function(u, ev)
				if ev.key == editKey and st.edit then
					relayAct(u, "keep", { text = ev.value })
				end
			end,
		},
	}, false, scope)
	editKey = f.key
end

local function swipes(cn, c: any)
	local done = kit.el(cn, "swl", "div", { class = "bd-sw bd-sw-l", ["aria-hidden"] = "true" })
	kit.glyph(done, "i", "check")
	kit.el(done, "t", "span", { class = "", text = L.done })
	kit.swipeActions(cn, "swr", { class = "bd-sw bd-sw-r" }, {
		{
			id = "move",
			class = "bd-sw-move",
			label = L.move,
			icon = "arrow-right",
			press = function(u)
				st.moving = if cardLookup[c.id] then c.id else nil
				renderNow(u)
			end,
		},
		{
			id = "del",
			class = "bd-sw-del",
			label = L.delete,
			icon = "trash",
			press = function(u)
				deleteCard(u, c.id)
			end,
		},
	})
end

local function renderCard(list, c: any, laneIdx0: number)
	local key = "c" .. c.id
	local edit = st.edit
	local editing = edit and edit.kind == "card" and edit.card == c.id
	local phone = props.phone == true
	local check = key .. "/ck"
	local cardChips = buildChips(c)
	local cur = st.cursor == c.id
	local checkTitle = if c.done then (L.markOpenSpace or L.markOpen) else (L.markDoneSpace or L.markDone)
	local cn = kit.place(scope, key, list, "div", {
		class = "bd-card" .. (if c.done then " done" else "") .. (if cur then " cur" else "")
			.. (if #cardChips > 0 then " has-meta" else "") .. (if editing then " editing" else ""),
		role = "listitem",
		["aria-label"] = c.text,
		["data-card"] = tostring(c.id),
		drag = { payload = key, threshold = 4 },
		motion = CARD_MOTION,
		swipe = if phone then CARD_SWIPE else nil,
		on = {
			click = function(u, ev)
				if string.sub(ev.target or "", 1, #key + 3) == key .. "/sw" then
					return
				elseif ev.target == check then
					toggleCard(u, c.id)
				elseif props.phone then
					openDetails(u, c.id)
				else
					selectCard(u, c.id, laneIdx0)
					sendEffect(u, "refocus", "1")
				end
			end,
			dblclick = function(u, ev)
				if ev.target ~= check then
					editCard(u, c.id)
				end
			end,
			contextmenu = function(u, ev)
				sendEffect(u, "card-menu", { card = c.id, at = at(ev) })
			end,
			swipe = function(u, ev)
				local verb, dir = string.match(ev.value, "^(%a+) (%a+)")
				if verb == "commit" and dir == "right" then
					relayAct(u, "toggle", { card = c.id })
				elseif verb == "commit" and dir == "left" then
					relayAct(u, "delete", { card = c.id })
				end
			end,
		},
	})
	kit.checkbox(cn, "ck", { class = "bd-ck", tabindex = "-1", ["aria-label"] = L.done, title = checkTitle }, c.done, "check")
	local m = kit.el(cn, "m", "div", { class = "bd-cm" })
	if editing then
		editorField(m, "edit:c" .. c.id, L.cardTitle or L.title, st.draft)
	else
		renderTitle(m, c)
	end
	renderChips(kit.el(m, "meta", "div", { class = "bd-cmeta" }), cardChips, false)
	if phone then
		swipes(cn, c)
	end
end

local function renderDraft(list, edit: any)
	local d = kit.place(scope, "draft", list, "div", { class = "bd-card draft editing" })
	kit.el(d, "ck", "span", { class = "bd-ck", ["aria-hidden"] = "true" })
	editorField(kit.el(d, "m", "div", { class = "bd-cm" }), "edit:new:" .. edit.lane .. ":" .. edit.at, L.newCard, st.draft)
end

local function renderLane(lanes, vis: any, laneIdx0: number, solo: boolean)
	local l = vis.lane
	local cards = vis.cards
	local key = "L" .. l.id
	local cardsKey = "l" .. l.id
	local edit = st.edit
	local folded = st.folded[l.id] == true
	local laneCur = (st.cursor == nil) and (st.lane == laneIdx0)
	local laneTitle = l.title or untitled()
	local isUntitled = l.title == nil or l.title == ""
	local isDoneLane = l.complete or (snap.doneLane ~= nil and snap.doneLane == laneIdx0)
	local count = #cards
	local sec = kit.place(scope, key, lanes, "section", {
		class = "bd-lane" .. (if isDoneLane then " done-lane" else "") .. (if folded then " folded" else "")
			.. (if laneCur then " cur" else "") .. (if count == 0 then " vacant" else "")
			.. (if solo then " solo" else ""),
		role = "listitem",
		["aria-label"] = laneTitle .. " · " .. tostring(count),
		["data-lane"] = tostring(l.id),
		-- A finger reorders lanes from the lane menu: a pan through a lane scrolls.
		drag = if props.phone == true then nil else { payload = key, threshold = 4 },
	})
	local renaming = edit and edit.kind == "lane" and edit.lane == l.id
	local head
	head = kit.el(sec, "h", "header", {
		class = if renaming then "bd-lh editing" else "bd-lh",
		on = {
			click = function(u, ev)
				local t = ev.target
				local name = head.prefix .. "t"
				if t == head.key or t == name or t == head.prefix .. "n" then
					if isList() and t ~= name then
						foldLane(u, l.id)
					else
						selectCard(u, nil, laneIdx0)
						sendEffect(u, "refocus", "1")
					end
				end
			end,
			contextmenu = function(u, ev)
				st.lane = laneIdx0
				if st.cursor and cardLookup[st.cursor] and cardLookup[st.cursor].laneIdx ~= (laneIdx0 + 1) then
					st.cursor = nil
				end
				renderNow(u)
				sendEffect(u, "lane-menu", { lane = laneIdx0, at = at(ev) })
			end,
		},
	})
	kit.button(head, "fold", {
		class = "icon-btn bd-fold",
		["aria-label"] = L.fold,
		title = L.fold,
		tabindex = "-1",
		["aria-expanded"] = if folded then "false" else "true",
		on = {
			click = function(u)
				foldLane(u, l.id)
			end,
		},
	}, "chev")
	if renaming then
		editorField(head, "edit:l" .. l.id, L.laneTitle or L.lane, st.draft)
	else
		kit.el(head, "t", "span", {
			class = if isUntitled then "bd-lt untitled" else "bd-lt",
			text = laneTitle,
			on = {
				dblclick = function(u)
					st.lane = laneIdx0
					startEdit(u, { kind = "lane", lane = l.id }, l.title or "")
				end,
			},
		})
	end
	kit.el(head, "n", "span", { class = "bd-ln", text = tostring(count) })
	kit.glyph(kit.el(head, "d", "span", { class = "bd-ldone", title = L.doneLane }), "i", "check")
	kit.el(head, "sp", "span", { class = "bd-sp" })
	kit.button(head, "plus", {
		class = "icon-btn bd-lb bd-lplus",
		["aria-label"] = L.newCardTop,
		title = L.newCardTop,
		tabindex = "-1",
		on = {
			click = function(u)
				addCardInLane(u, l.id, true)
			end,
		},
	}, "plus")
	kit.button(head, "more", {
		class = "icon-btn bd-lb bd-lmore",
		["aria-label"] = L.laneMenu,
		title = L.laneMenu,
		tabindex = "-1",
		on = {
			click = function(u)
				st.lane = laneIdx0
				if st.cursor and cardLookup[st.cursor] and cardLookup[st.cursor].laneIdx ~= (laneIdx0 + 1) then
					st.cursor = nil
				end
				renderNow(u)
				sendEffect(u, "lane-menu", { lane = laneIdx0 })
			end,
		},
	}, "more")

	local list = kit.place(scope, cardsKey, sec, "div", {
		class = "bd-cards",
		role = "list",
		["data-drop-accept"] = "c",
		on = {
			drop = function(u, ev)
				local cStr, slotStr = string.match(ev.value, "^c(%d+)\t(%d+)\t")
				local cardId = tonumber(cStr or "")
				local slot0 = tonumber(slotStr or "")
				if cardId and slot0 ~= nil then
					moveTo(u, cardId, laneIdx0, slot0)
				end
			end,
		},
	})
	local adding = edit and edit.kind == "new" and edit.lane == l.id
	for i, c in cards do
		if adding and edit.at == i - 1 then
			renderDraft(list, edit)
		end
		renderCard(list, c, laneIdx0)
	end
	if adding and edit.at >= #cards then
		renderDraft(list, edit)
	end
	kit.button(sec, "add", {
		class = "bd-add",
		tabindex = "-1",
		on = {
			click = function(u)
				addCardInLane(u, l.id, false)
			end,
		},
	}, "plus", L.addCard)
end

local function newLane(lanes, edit: any)
	local sec = kit.el(lanes, "newlane", "section", { class = "bd-lane draft" })
	editorField(kit.el(sec, "h", "header", { class = "bd-lh editing" }), "edit:newlane:" .. edit.at, L.newLane or L.lane, st.draft)
end

local function countText(): string
	if not snap or not snap.lanes then
		return ""
	end
	local open, done, shown = 0, 0, 0
	for i, lane in snap.lanes do
		for _, c in lane.cards do
			if c.done then
				done += 1
			else
				open += 1
			end
		end
		if visible[i] then
			shown += #visible[i].cards
		end
	end
	if trim(st.filter) ~= "" then
		return tostring(shown) .. " of " .. tostring(open + done)
	elseif props.hideDone and done > 0 then
		return (string.gsub(string.gsub(L.countHidden or "__OPEN__ open · __DONE__ done hidden", "__OPEN__", tostring(open)), "__DONE__", tostring(done)))
	end
	return (string.gsub(string.gsub(L.countOpenDone or "__OPEN__ open · __DONE__ done", "__OPEN__", tostring(open)), "__DONE__", tostring(done)))
end

local function renderBar(top)
	local b = kit.toolbar(top, "bar", { class = "bd-bar", ["aria-label"] = L.board })
	kit.glyph(kit.el(b, "ic", "span", { class = "bd-ic", ["aria-hidden"] = "true" }), "i", "kanban")
	local loc = kit.el(b, "loc", "span", { class = "bd-loc", title = props.path })
	kit.el(loc, "dir", "span", { class = "bd-dir", text = props.dir })
	kit.el(loc, "name", "span", { class = "bd-name", text = props.name })
	kit.el(b, "hint", "span", {
		class = if snap and snap.missing then "bd-hint on" else "bd-hint",
		text = L.newFile,
		title = L.newFileHint,
	})
	kit.el(b, "sp", "span", { class = "bd-sp" })
	kit.el(b, "count", "span", { class = "bd-count", text = countText() })
	kit.search(b, "find", { class = "fld bd-find" }, "filter", {
		class = "",
		["aria-label"] = L.filterCards,
		spellcheck = "true",
		placeholder = L.filter,
		value = st.filter,
		debounce = 60,
		keys = { down = "next", escape = "clear" },
		on = {
			input = function(u, ev)
				if st.filter ~= ev.value then
					st.filter = ev.value
					renderNow(u)
				end
			end,
			submit = function(u)
				if not st.cursor then
					stepCursor(u, 1)
				end
				sendEffect(u, "refocus", "1")
			end,
			shortcut = function(u, ev)
				if ev.value == "next" then
					if not st.cursor then
						stepCursor(u, 1)
					end
					sendEffect(u, "refocus", "1")
				else
					st.filter = ""
					sendEffect(u, "refocus", "1")
					renderNow(u)
				end
			end,
		},
	})
	kit.toggle(b, "hide", {
		class = "icon-btn bd-hb",
		["aria-label"] = L.hideDone,
		title = L.hideDone,
		on = {
			click = function(u)
				runChord(u, "hide_done")
			end,
		},
	}, props.hideDone == true, "eye-off")
	kit.segmented(
		kit.el(b, "modes", "span", { class = "bd-modes" }),
		"seg",
		{ class = "seg mode-seg", ["aria-label"] = L.showAs, title = L.switchView },
		{ { id = "board", label = L.viewBoard }, { id = "list", label = L.viewList } },
		props.view,
		function(u, mode)
			sendEffect(u, "view", mode)
			sendEffect(u, "refocus", "1")
		end,
		"span"
	)
	kit.button(b, "more", {
		class = "icon-btn bd-hb",
		["aria-label"] = L.boardMenu,
		title = L.boardMenu,
		on = {
			click = function(u, ev)
				sendEffect(u, "more", at(ev))
			end,
		},
	}, "more")
end

local function renderLaneChips(top)
	local items = {}
	local onscreen = st.onscreen or (if snap.lanes[1] then snap.lanes[1].id else nil)
	for i, v in visible do
		table.insert(items, {
			id = v.lane.id,
			title = v.lane.title or untitled(),
			count = #v.cards,
		})
	end
	kit.tabs(top, "chips", {
		class = if #items < 2 then "bd-chips solo" else "bd-chips",
		["aria-label"] = L.lanes,
	}, items, onscreen, function(u, id)
		st.onscreen = id
		sendEffect(u, "jump", tostring(id))
		renderNow(u)
	end, function(tab, l)
		kit.el(tab, "t", "span", { class = "lbl", text = l.title })
		kit.el(tab, "n", "span", { class = "n", text = tostring(l.count) })
	end)
end

local function renderSubtasks(body, c: any)
	local phone = props.phone == true
	kit.el(body, "subs-l", "div", { class = "bd-sh-label", text = L.subtasks })
	local subs = kit.el(body, "subs", "div", {
		class = "bd-sh-subs",
		role = "group",
		["aria-label"] = L.subtasks,
		on = {
			drop = function(u, ev)
				local payload, index = string.match(ev.value, "^s(%d+)\t(%d+)")
				local from0, to0 = tonumber(payload or ""), tonumber(index or "")
				if from0 ~= nil and to0 ~= nil then
					moveSubtask(u, c.id, from0, to0)
				end
			end,
		},
	})
	local count = #c.subs
	for i, s in c.subs do
		local index0 = i - 1
		local n = tostring(index0)
		local row = kit.el(subs, "s" .. n, "div", {
			class = if s.done then "bd-sub done" else "bd-sub",
			drag = { payload = "s" .. n, threshold = 4, axis = "y" },
			motion = SUB_MOTION,
			swipe = if phone then SUB_SWIPE else nil,
			on = {
				swipe = function(u, ev)
					if string.match(ev.value, "^commit left") then
						relayAct(u, "sub-drop", { card = c.id, index = index0 })
					end
				end,
				contextmenu = function(u, ev)
					sendEffect(u, "sub-menu", { index = index0, count = count, at = at(ev) })
				end,
			},
		})
		kit.glyph(kit.el(row, "grip", "span", { class = "bd-sub-grip", ["aria-hidden"] = "true" }), "i", "grip")
		local ck = kit.checkbox(row, "ck", {
			class = "bd-sub-ck",
			on = {
				click = function(u)
					toggleSubtask(u, c.id, index0)
				end,
				keydown = function(u, ev)
					if ev.alt and (ev.value == "ArrowUp" or ev.value == "ArrowDown") then
						local to0 = if ev.value == "ArrowUp" then index0 - 1 else index0 + 1
						if to0 >= 0 and to0 < count then
							moveSubtask(u, c.id, index0, to0)
						end
					end
				end,
			},
		}, s.done)
		kit.glyph(kit.el(ck, "c", "span", { class = "bd-ck" }), "i", "check")
		kit.el(ck, "t", "span", { class = "lbl", text = s.text })
		kit.button(row, "x", {
			class = "icon-btn bd-sub-x",
			["aria-label"] = L.delete,
			title = L.delete,
			on = {
				click = function(u)
					dropSubtask(u, c.id, index0)
				end,
			},
		}, "x")
	end
	kit.field(body, "subin", {
		class = "bd-sub-add",
		["aria-label"] = L.addSubtask,
		spellcheck = "true",
		placeholder = L.addSubtask,
		value = "",
		on = {
			submit = function(u, ev, field)
				addSubtask(u, c.id, ev.value)
				view.field(u, field.key, "")
			end,
		},
	})
end

local function renderDue(body, c: any)
	local box = kit.el(body, "due", "div", { class = "bd-sh-due", role = "group", ["aria-label"] = L.due })
	kit.glyph(box, "i", "calendar")
	local dueVal = c.due or ""
	local function dueOn(u, ev)
		local val = trim(ev.value)
		if val == "" then
			setCardDue(u, c.id, false)
		elseif parseDateStr(val) then
			setCardDue(u, c.id, val)
		end
	end
	kit.field(box, "on", {
		class = "bd-due-on",
		["aria-label"] = L.due,
		spellcheck = "true",
		type = "date",
		placeholder = "YYYY-MM-DD",
		value = dueVal,
		debounce = 600,
		on = { input = dueOn, submit = dueOn },
	})
	for _, choice in { { 0, L.today }, { 1, L.tomorrow }, { 7, L.week } } do
		local days = choice[1]
		kit.button(box, tostring(days), {
			class = "chip bd-chip bd-due-pick",
			on = {
				click = function(u)
					setCardDue(u, c.id, addDaysToToday(days))
				end,
			},
		}, nil, choice[2])
	end
	if dueVal ~= "" then
		kit.button(box, "none", {
			class = "chip bd-chip bd-due-pick quiet",
			on = {
				click = function(u)
					setCardDue(u, c.id, false)
				end,
			},
		}, nil, L.noDue)
	end
end

local function renderDetails(main, entry: any)
	local c = entry.card
	local laneName = entry.lane.title or untitled()
	local sheet = kit.el(main, "sheet", "aside", {
		class = if c.done then "bd-sheet done" else "bd-sheet",
		["aria-label"] = L.cardDetails,
	})
	local head = kit.el(sheet, "head", "div", { class = "bd-sh-head" })
	kit.el(head, "lane", "span", { class = "bd-sh-lane", text = string.gsub(L.inLane or "__VAL__", "__VAL__", laneName) })
	kit.el(head, "sp", "span", { class = "bd-sp" })
	kit.button(head, "x", {
		class = "icon-btn bd-hb",
		["aria-label"] = L.closeDetails,
		title = L.close,
		on = {
			click = function(u)
				closeDetails(u)
			end,
		},
	}, "x")

	local body = kit.el(sheet, "body", "div", { class = "bd-sh-body" })
	local top = kit.el(body, "top", "div", { class = "bd-sh-top" })
	kit.checkbox(top, "ck", {
		class = "bd-ck",
		["aria-label"] = L.done,
		title = L.done,
		on = {
			click = function(u)
				toggleCard(u, c.id)
			end,
		},
	}, c.done, "check")

	local titleVal = if not props.phone then c.text elseif st.titleSource then bareTitle(c.text) else plainTitle(c)
	local t = kit.field(top, "title" .. c.id .. ":" .. st.fields, {
		class = "bd-sh-title",
		["aria-label"] = L.title,
		spellcheck = "true",
		rows = "1",
		value = titleVal,
		debounce = 500,
		keys = { escape = "restore" },
		on = {
			input = function(u, ev)
				if ev.key == titleKey then
					local val = trim(string.gsub(ev.value, "[\n\r]", " "))
					if val ~= "" then
						capCall(u, "edit", { card = c.id, text = val, retitle = props.phone == true }, function()
							fetchSnapshot(u)
							renderNow(u)
						end)
					end
				end
			end,
			focus = function(u)
				if props.phone and not st.titleSource then
					st.titleSource = true
					renderNow(u)
				end
			end,
			blur = function(u, ev)
				if ev.key == titleKey then
					st.titleSource = false
					local val = trim(string.gsub(ev.value, "[\n\r]", " "))
					if val ~= "" then
						relayAct(u, "retitle", { card = c.id, text = val, retitle = props.phone == true })
					else
						st.fields += 1
						renderNow(u)
					end
				end
			end,
			keydown = function(u, ev)
				if ev.value == "Enter" and not ev.shift then
					sendEffect(u, "refocus", "1")
				end
			end,
			shortcut = function(u)
				st.fields += 1
				st.titleSource = false
				sendEffect(u, "refocus", "1")
				renderNow(u)
			end,
		},
	}, true, scope)
	titleKey = t.key

	local tags = kit.el(body, "chips", "div", { class = "bd-sh-chips" })
	local chipList = {}
	for _, tag in c.tags do
		table.insert(chipList, {
			k = "t:" .. tag,
			kind = "tag",
			text = tag,
			title = string.gsub(L.tagTitle or "#__VAL__", "__VAL__", tag),
		})
	end
	if c.due then
		local lbl, left = dueLabel(c.due)
		table.insert(chipList, {
			k = "due",
			kind = "due",
			text = lbl,
			left = left,
			title = string.gsub(L.dueTitle or "Due __VAL__", "__VAL__", c.due),
		})
	end
	renderChips(tags, chipList, true)
	kit.field(tags, "tag", {
		class = "bd-sh-tag",
		["aria-label"] = L.newTag,
		spellcheck = "true",
		placeholder = "#" .. L.tagHint,
		enterkeyhint = "done",
		value = "",
		on = {
			submit = function(u, ev, field)
				addCardTag(u, c.id, ev.value)
				view.field(u, field.key, "")
			end,
		},
	})

	renderDue(body, c)
	renderSubtasks(body, c)

	local notesVal = if props.phone then notesProse(c.notes or "") else (c.notes or "")
	kit.el(body, "notes-l", "div", { class = "bd-sh-label", text = L.notes })
	kit.field(body, "notes" .. c.id, {
		class = "bd-sh-notes",
		["aria-label"] = L.notes,
		spellcheck = "true",
		placeholder = L.notesHint,
		value = notesVal,
		debounce = 600,
		keys = { escape = "leave" },
		on = {
			input = function(u, ev)
				setCardNotes(u, c.id, ev.value)
			end,
			blur = function(u, ev)
				relayAct(u, "notes", { card = c.id, text = ev.value })
			end,
			shortcut = function(u)
				sendEffect(u, "refocus", "1")
			end,
		},
	}, true, scope)

	local ck = "c" .. c.id
	local pill = kit.toolbar(sheet, "pill", { class = "bd-pill", ["aria-label"] = L.cardDetails })
	kit.button(pill, "move", {
		class = "bd-pill-btn",
		on = {
			click = function(u)
				st.moving = c.id
				renderNow(u)
			end,
		},
	}, "arrow-right", L.move)
	kit.button(pill, "del", {
		class = "bd-pill-btn bad",
		on = {
			click = function(u)
				deleteCard(u, c.id)
			end,
		},
	}, "trash", L.delete)
	kit.button(pill, "done", {
		class = "bd-pill-btn primary",
		on = {
			click = function(u)
				toggleCard(u, c.id)
			end,
		},
	}, "check", if c.done then L.markOpen else L.markDone)
end

local function renderMoveSheet(top, entry: any)
	local c = entry.card
	local sheet = kit.dialog(top, "move", { class = "bd-move", ["aria-label"] = L.moveCard }, function(u)
		st.moving = nil
		renderNow(u)
	end)
	local head = kit.el(sheet, "h", "div", { class = "bd-move-h" })
	kit.el(head, "t", "span", { class = "bd-move-t", text = L.moveCard })
	kit.el(head, "s", "span", { class = "bd-move-s", text = plainTitle(c) })
	for i, v in visible do
		local lidx0 = i - 1
		local lane = v.lane
		local row = kit.el(sheet, "l" .. lidx0, "div", { class = if i == entry.laneIdx then "bd-move-row here" else "bd-move-row" })
		kit.el(row, "t", "span", { class = "lbl", text = lane.title or untitled() })
		kit.el(row, "n", "span", { class = "n", text = tostring(#v.cards) })
		kit.button(row, "top", {
			class = "chip bd-chip",
			["aria-label"] = L.toTop,
			title = L.toTop,
			on = {
				click = function(u)
					st.moving = nil
					sendEffect(u, "haptic", "medium")
					moveTo(u, c.id, lidx0, 0)
				end,
			},
		}, nil, L.toTop)
		kit.button(row, "end", {
			class = "chip bd-chip",
			["aria-label"] = L.toBottom,
			title = L.toBottom,
			on = {
				click = function(u)
					st.moving = nil
					sendEffect(u, "haptic", "medium")
					moveTo(u, c.id, lidx0, #v.cards)
				end,
			},
		}, nil, L.toBottom)
	end
end

local function renderBoardPill(top)
	local pill = kit.toolbar(top, "pill", { class = "bd-pill bd-board-pill", ["aria-label"] = L.board })
	kit.toggle(pill, "hide", {
		class = "bd-pill-btn",
		["aria-label"] = L.hideDone,
		title = L.hideDone,
		on = {
			click = function(u)
				runChord(u, "hide_done")
			end,
		},
	}, props.hideDone == true, "eye-off")
	kit.button(pill, "new", {
		class = "bd-pill-btn primary",
		on = {
			click = function(u)
				local cur = snap and snap.lanes[st.lane + 1]
				cur = cur or (snap and snap.lanes[1])
				if cur then
					addCardInLane(u, cur.id, true)
				end
			end,
		},
	}, "plus", L.newCard)
end

local function renderState(top)
	local box = kit.el(top, "state", "div", { class = "bd-state" })
	if props.phase == "loading" or not snap then
		local skel = kit.el(box, "skel", "div", { class = "bd-skel", ["aria-label"] = L.loading })
		for l, count in { 3, 2, 1 } do
			local column = kit.el(skel, l, "div", { class = "bd-skel-lane" })
			kit.el(column, "h", "i", { class = "bd-skel-h" })
			for c = 1, count do
				kit.el(column, c, "i", { class = "bd-skel-card" })
			end
		end
		return
	end
	local acts = kit.empty(box, "err", { class = "empty bd-card-state", role = "alert" }, props.errorTitle or "", props.error or "", "x", FAILED)
	kit.button(acts, "retry", {
		class = "btn",
		on = {
			click = function(u)
				sendEffect(u, "retry", "")
			end,
		},
	}, nil, L.retry)
	kit.button(acts, "md", {
		class = "btn quiet",
		on = {
			click = function(u)
				runChord(u, "open_markdown")
			end,
		},
	}, nil, L.openMarkdown)
end

local function renderEmpty(lanes)
	local acts = kit.empty(lanes, "empty", { class = "empty bd-empty" }, L.noLanes, L.noLanesHint, "kanban", EMPTY)
	kit.button(acts, "tpl", {
		class = "btn",
		on = {
			click = function(u)
				capCall(u, "template", {}, function()
					st.lane = 0
					sendEffect(u, "refocus", "1")
					fetchSnapshot(u)
					renderNow(u)
				end)
			end,
		},
	}, nil, L.template)
	kit.button(acts, "lane", {
		class = "btn quiet",
		on = {
			click = function(u)
				runChord(u, "new_lane")
			end,
		},
	}, "plus", L.addLane)
end

local function draw(root)
	scope = root
	kit.style(root, LOOK)
	local m = props
	local ready = m.phase == "ready" and snap ~= nil
	local top = kit.el(root, "root", "div", {
		class = "tn-board" .. (if m.view == "list" then " list" else "") .. (if m.phone then " phone" else "")
			.. (if st.filter ~= "" then " filtering" else "") .. (if ready then "" else " noted")
			.. (if ready and st.details then " sheeted" else "") .. (if ready and #snap.lanes == 0 then " bare" else ""),
		role = "region",
		["aria-label"] = m.name,
		on = {
			contextmenu = function(u, ev)
				local t = ev.target or ""
				if not (string.match(t, "^c%d") or string.match(t, "^L%d") or string.match(t, "^edit")) then
					sendEffect(u, "menu", at(ev))
				end
			end,
		},
	})
	renderBar(top)
	if not ready then
		renderState(top)
		return
	end
	renderLaneChips(top)
	local main = kit.el(top, "main", "div", { class = "bd-main" })
	local lanes = kit.el(main, "lanes", "div", {
		class = "bd-lanes",
		tabindex = "0",
		role = "list",
		["aria-label"] = L.lanes,
		["data-drop-accept"] = "L",
		on = {
			drop = function(u, ev)
				local lStr, slotStr = string.match(ev.value, "^L(%d+)\t(%d+)\t")
				local entry = laneLookup[tonumber(lStr or "")]
				local slot0 = tonumber(slotStr or "")
				if entry and slot0 ~= nil then
					dropLane(u, entry.idx - 1, math.min(slot0, #snap.lanes - 1))
				end
			end,
		},
	})
	local solo = #visible == 1
	local edit = st.edit
	for i, vis in visible do
		if edit and edit.kind == "new_lane" and edit.at == i - 1 then
			newLane(lanes, edit)
		end
		renderLane(lanes, vis, i - 1, solo)
	end
	if edit and edit.kind == "new_lane" and edit.at >= #visible then
		newLane(lanes, edit)
	end
	kit.button(lanes, "addlane", {
		class = "bd-add-lane",
		tabindex = "-1",
		on = {
			click = function(u)
				runChord(u, "new_lane")
			end,
		},
	}, "plus", L.addLane)
	if #snap.lanes == 0 then
		renderEmpty(lanes)
	end
	local detEntry = if st.details then cardLookup[st.details] else nil
	if detEntry then
		renderDetails(main, detEntry)
	end
	renderBoardPill(top)
	local mvEntry = if st.moving then cardLookup[st.moving] else nil
	if mvEntry then
		renderMoveSheet(top, mvEntry)
	end
end

renderNow = function(ui)
	recompute()
	editKey, titleKey = nil, nil
	view.render(ui, "", nil, draw)
	syncMirror(ui)
end

-- ------------------------------------------------------------------- host events

local function handleHostEvent(ui, ev): boolean
	if ev.key ~= "board" then
		return false
	end
	if ev.ev == "scroll" then
		local laneId = tonumber(ev.value)
		if laneId and laneLookup[laneId] and st.onscreen ~= laneId then
			st.onscreen = laneId
			renderNow(ui)
		end
		return true
	end
	local msg = jsonDecode(ev.value)
	if type(msg) ~= "table" then
		return true
	end
	local cmd = msg.cmd or msg.act
	if cmd == "chord" and type(msg.chord) == "string" then
		runChord(ui, msg.chord)
	elseif cmd == "select" and type(msg.card) == "number" then
		local entry = cardLookup[msg.card]
		if entry then
			selectCard(ui, msg.card, entry.laneIdx - 1)
		end
	elseif cmd == "select_lane" and type(msg.lane) == "number" then
		local info = snap and snap.lanes[msg.lane + 1]
		if info then
			selectCard(ui, nil, msg.lane)
		end
	elseif cmd == "type" and type(msg.text) == "string" then
		if st.edit then
			st.draft = msg.text
			renderNow(ui)
		end
	elseif cmd == "commit" and type(msg.text) == "string" then
		commitEdit(ui, msg.text, false)
	elseif cmd == "keep" and type(msg.text) == "string" then
		commitEdit(ui, msg.text, false)
	elseif cmd == "filter" and type(msg.text) == "string" then
		st.filter = msg.text
		renderNow(ui)
	elseif cmd == "fold" and type(msg.lane) == "number" then
		local lane = snap and snap.lanes[msg.lane + 1]
		if lane then
			foldLane(ui, lane.id)
		end
	elseif cmd == "page" and type(msg.card) == "number" then
		openDetails(ui, msg.card)
	elseif cmd == "close_details" then
		closeDetails(ui)
	elseif cmd == "move_sheet" and type(msg.card) == "number" then
		st.moving = if cardLookup[msg.card] then msg.card else nil
		renderNow(ui)
	elseif cmd == "chip" and type(msg.lane) == "number" then
		local lane = snap and snap.lanes[msg.lane + 1]
		if lane then
			st.onscreen = lane.id
			sendEffect(ui, "jump", tostring(lane.id))
			renderNow(ui)
		end
	elseif cmd == "toggle" and type(msg.card) == "number" then
		toggleCard(ui, msg.card)
	elseif cmd == "edit" and type(msg.card) == "number" then
		editCard(ui, msg.card)
	elseif cmd == "delete" and type(msg.card) == "number" then
		deleteCard(ui, msg.card)
	elseif cmd == "move_to" and type(msg.card) == "number" and type(msg.lane) == "number" then
		moveTo(ui, msg.card, msg.lane, msg.slot or 0)
	elseif cmd == "add_card" and type(msg.lane) == "number" then
		local lane = snap and snap.lanes[msg.lane + 1]
		if lane then
			addCardInLane(ui, lane.id, msg.top == true)
		end
	elseif cmd == "rename_lane" and type(msg.lane) == "number" then
		local lane = snap and snap.lanes[msg.lane + 1]
		if lane then
			st.lane = msg.lane
			startEdit(ui, { kind = "lane", lane = lane.id }, lane.title or "")
		end
	elseif cmd == "delete_lane" and type(msg.lane) == "number" then
		deleteLane(ui, msg.lane)
	elseif cmd == "sub_drop" or cmd == "sub-drop" then
		if type(msg.card) == "number" and type(msg.index) == "number" then
			dropSubtask(ui, msg.card, msg.index)
		end
	elseif cmd == "sub_move" and type(msg.from) == "number" and type(msg.to) == "number" and st.details then
		moveSubtask(ui, st.details, msg.from, msg.to)
	elseif cmd == "retitle" and type(msg.card) == "number" and type(msg.text) == "string" then
		capCall(ui, "edit", { card = msg.card, text = msg.text, retitle = msg.retitle == true }, function()
			fetchSnapshot(ui)
			renderNow(ui)
		end)
	elseif cmd == "notes" and type(msg.card) == "number" and type(msg.text) == "string" then
		setCardNotes(ui, msg.card, msg.text)
	end
	return true
end

local function restoreMirror(m: any)
	if type(m) ~= "table" then
		return
	end
	st.cursor = m.cursor
	st.lane = m.lane or 0
	st.filter = m.filter or ""
	st.draft = m.draft or ""
	st.details = m.details
	st.moving = m.moving
	st.onscreen = m.onscreen
	st.folded = {}
	if type(m.folded) == "table" then
		for _, id in m.folded do
			st.folded[id] = true
		end
	end
	if m.editing == "card" and (m.editCard or st.cursor) then
		st.edit = { kind = "card", card = m.editCard or st.cursor }
	elseif m.editing == "lane" and (m.editLane or (snap and snap.lanes[st.lane + 1])) then
		local lid = m.editLane or snap.lanes[st.lane + 1].id
		st.edit = { kind = "lane", lane = lid }
	elseif m.editing == "new" and (m.editLane or (snap and snap.lanes[st.lane + 1])) then
		local lid = m.editLane or snap.lanes[st.lane + 1].id
		st.edit = { kind = "new", lane = lid, at = m.editAt or shownLaneCount(st.lane) }
	elseif m.editing == "new_lane" then
		st.edit = { kind = "new_lane", at = m.editAt or (st.lane + 1) }
	end
end

local function mount(ui, data)
	props, L = data, data.labels
	ui.cap.subscribe("board")
	fetchSnapshot(ui)
	restoreMirror(data.mirror)
	renderNow(ui)
end

local function update(ui, data)
	props, L = data, data.labels
	fetchSnapshot(ui)
	renderNow(ui)
end

return {
	mount = mount,
	update = update,
	event = function(ui, ev)
		if handleHostEvent(ui, ev) then
			return
		end
		view.event(ui, ev)
	end,
	changed = function(ui, _handle, _rev)
		fetchSnapshot(ui)
		renderNow(ui)
	end,
	reply = function(ui, ticket, ok, value)
		local cb = pendingCalls[ticket]
		pendingCalls[ticket] = nil
		if cb then
			cb(ok, value)
		elseif ok then
			fetchSnapshot(ui)
			renderNow(ui)
		end
	end,
	unmount = function()
		view.reset()
		pendingCalls = {}
		lastMirrorJson = ""
	end,
}
