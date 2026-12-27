-- Schedule: {id, title, text, kind, plan, status, next, was, again, running, last, report, by, free, module}. A kind is remind (the text
-- is said), do (the assistant gets the text; free: it need not ask then) or run (the text names a script, module "automations", or what a program has ready). A plan is {repeat, time, date, days, day_of_month, every, unit, from}; older
-- ones may have {every_minutes, until}, for several times on a day. Times are local, as
-- "2026-12-24 15:30", so they can be compared as they are. All dates are worked out here, never by a model.
local kept = app.read() or {}
local jobs = kept.jobs or {}
local scripts = app.scripts  -- nil while the module is only tried out
local SCRIPTS = "automations"
local next_id = kept.next or 1

local WEEK = { "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday" }
local MONTHS = { "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec" }
local REPEATS = { { "once", "Once" }, { "every", "Every…" }, { "daily", "Every day" }, { "weekdays", "Workdays" }, { "weekly", "Chosen days" }, { "monthly", "Monthly" } }
local UNITS = { { "minutes", "minutes" }, { "hours", "hours" }, { "days", "days" } }
local SIZE = { minutes = 1, hours = 60, days = 24 * 60 }
local MOST = 50
local LATE = 12 * 60  -- minutes after which a repeating job waits for its next time
local AGAIN = 5       -- minutes until another try

local function trim(text)
  return tostring(text or ""):match("^%s*(.-)%s*$")
end

local function big(text)
  return text:sub(1, 1):upper() .. text:sub(2)
end

local function cut(text, most)
  local at = utf8.offset(text, most + 1)
  return at and at <= #text and text:sub(1, at - 1) .. "…" or text
end

local function save()
  app.write({ next = next_id, jobs = jobs })
end

-- Changes the list and keeps it, or leaves it as it was.
local function change(work)
  local before, id = {}, next_id
  for i, job in ipairs(jobs) do
    before[i] = {}
    for key, value in pairs(job) do before[i][key] = value end
  end
  local fine, given = pcall(function()
    local given = work()
    save()
    return given
  end)
  if not fine then
    jobs, next_id = before, id
    error(given, 0)
  end
  return given
end

-- ---- When

local function clock(minutes)
  return ("%02d:%02d"):format(minutes // 60, minutes % 60)
end

-- "9", "9:30", "17.30", "5 pm": minutes since midnight.
local function minutes(text, what)
  local hour, minute, half = trim(text):lower():match("^(%d%d?)[:.]?(%d?%d?)%s*([ap]?)%.?m?%.?$")
  hour = tonumber(hour)
  if hour and (minute == "" or #minute == 2) then
    minute = tonumber(minute) or 0
    if half ~= "" and hour >= 1 and hour <= 12 then hour = hour % 12 + (half == "p" and 12 or 0) end
    if hour <= 23 and minute <= 59 then return hour * 60 + minute end
  end
  error((what or "The time") .. " must be like 09:00 or 17:30, not \"" .. trim(text) .. "\".", 0)
end

local function day(text)
  text = trim(text):lower()
  if app.days(text) then return text end
  if text == "today" then return (app.date(0)) end
  if text == "tomorrow" then return (app.date(1)) end
  local ahead = text:match("^%+(%d%d?%d?)$")
  if ahead then return (app.date(tonumber(ahead))) end
  if #text >= 3 and text:match("^%a+$") then
    for number, name in ipairs(WEEK) do
      if name:sub(1, #text) == text then
        local _, now = app.date(0)
        return (app.date((number - now - 1) % 7 + 1))
      end
    end
  end
  error("I don't know the day \"" .. text .. "\". Write it like 2026-12-24, tomorrow, fri or +3.", 0)
end

local function weekdays(text)
  local on = {}
  for word in trim(text):lower():gmatch("%a+") do
    local found
    if #word >= 2 and word ~= "and" then
      for number, name in ipairs(WEEK) do
        if name:sub(1, #word) == word or name .. "s" == word then found = number end
      end
      if not found then error("I don't know the day \"" .. word .. "\". Write days like mon, thu.", 0) end
      on[found] = true
    end
  end
  local days = {}
  for number, name in ipairs(WEEK) do if on[number] then days[#days + 1] = name end end
  if #days == 0 then error("Choose at least one day.", 0) end
  return table.concat(days, ", ")
end

-- What was asked for, made into a clean plan, or an error that says what to fix.
local function plan_of(given)
  if given["repeat"] == "every" then
    local every, unit = math.tointeger(tonumber(given.every)), given.unit or "minutes"
    if not SIZE[unit] then error("unit must be minutes, hours or days", 0) end
    if not every or every < 1 or every * SIZE[unit] > 366 * 24 * 60 then error("Every needs a whole number, such as 30 minutes or 2 hours.", 0) end
    if given.kind == "do" and every * SIZE[unit] < 5 then error("The assistant can do something every 5 minutes at most.", 0) end
    -- It counts from now; days have a time of day.
    local time = unit == "days" and clock(minutes(given.time)) or nil
    return { ["repeat"] = "every", every = every, unit = unit, time = time, from = time and app.date(0) .. " " .. time or app.clock() }
  end
  local plan = { ["repeat"] = given["repeat"] or "once", time = clock(minutes(given.time)) }
  local kind = plan["repeat"]
  if kind == "once" then
    if trim(given.date) ~= "" then plan.date = day(given.date)
    else plan.date = (app.date(plan.time > app.clock():sub(12) and 0 or 1)) end -- "at three" is the next three o'clock
  elseif kind == "weekly" then
    plan.days = weekdays(given.days)
  elseif kind == "monthly" then
    local number = math.tointeger(tonumber(given.day_of_month))
    if not number or number < 1 or number > 31 then error("Monthly needs the day of the month, from 1 to 31.", 0) end
    plan.day_of_month = number
  elseif kind ~= "daily" and kind ~= "weekdays" then
    error("repeat must be once, every, daily, weekdays, weekly or monthly", 0)
  end
  return plan
end

local function in_minutes(time)
  return (app.days(time:sub(1, 10)) or 0) * 24 * 60 + minutes(time:sub(12))
end

local function later(time, by)
  local all = in_minutes(time) + by
  return app.date(all // (24 * 60)) .. " " .. clock(all % (24 * 60))
end

local function runs_on(plan, ahead, weekday, date)
  local kind = plan["repeat"]
  if kind == "once" then return date == plan.date end
  if kind == "daily" then return true end
  if kind == "weekdays" then return weekday <= 5 end
  if kind == "weekly" then return plan.days:find(WEEK[weekday], 1, true) ~= nil end
  local number = tonumber(date:sub(9))
  return number == plan.day_of_month or number < plan.day_of_month and app.date(ahead + 1):sub(9) == "01" -- the 31st is the last of a shorter month
end

-- The first time strictly after `after`, or "" if there is none.
local function next_time(plan, after)
  if plan["repeat"] == "every" then
    local step, gone = plan.every * SIZE[plan.unit], in_minutes(after) - in_minutes(plan.from)
    local first = plan.unit == "days" and 0 or 1 -- a timer first runs out; a day's time may still come today
    return later(plan.from, math.max(gone // step + 1, first) * step)
  end
  local start = minutes(plan.time)
  local last = plan.every_minutes and minutes(plan["until"]) or start
  local from = app.days(plan["repeat"] == "once" and plan.date or after:sub(1, 10))
  for ahead = from, from + 62 do
    local date, weekday = app.date(ahead)
    if runs_on(plan, ahead, weekday, date) then
      for minute = start, last, plan.every_minutes or 24 * 60 do
        local time = date .. " " .. clock(minute)
        if time > after then return time end
      end
    end
    if plan["repeat"] == "once" then return "" end
  end
  return ""
end

local function describe(plan)
  if plan["repeat"] == "every" then
    local what = plan.every == 1 and "Every " .. plan.unit:sub(1, -2) or "Every " .. plan.every .. " " .. plan.unit
    return plan.time and what .. " at " .. plan.time or what
  end
  local names = (plan.days or ""):gsub("%a+", big)
  local which = ({ once = "Once", daily = "Every day", weekdays = "Workdays", weekly = names, monthly = "Monthly on day " .. tostring(plan.day_of_month) })[plan["repeat"]]
  if plan.every_minutes then return ("%s, every %d min from %s to %s"):format(which, plan.every_minutes, plan.time, plan["until"]) end
  return which .. " at " .. plan.time
end

local function spoken(time)
  local ahead = app.days(time:sub(1, 10))
  if not ahead then return time end
  local near = ({ [-1] = "yesterday", [0] = "today", [1] = "tomorrow" })[ahead]
  local _, weekday = app.date(ahead)
  return (near or big(WEEK[weekday]:sub(1, 3)) .. " " .. tonumber(time:sub(9, 10)) .. " " .. MONTHS[tonumber(time:sub(6, 7))]) .. " " .. time:sub(12)
end

-- ---- The list

local function find(id)
  for at, job in ipairs(jobs) do
    if job.id == id then return job, at end
  end
  error("There is no job " .. tostring(id) .. ".", 0)
end

local function text_of(text, what)
  text = cut(trim(text), 2000)
  if text == "" then error(what .. " is empty.", 0) end
  return text
end

local function kind_of(kind)
  if kind ~= "remind" and kind ~= "do" and kind ~= "run" then error("kind must be remind, do or run", 0) end
  return kind
end

-- The scripts, and what programs have ready to start.
local function triggers()
  local all = {}
  for _, it in ipairs(scripts and scripts.list() or {}) do
    all[#all + 1] = { module = SCRIPTS, name = it.name, title = it.about ~= "" and it.about .. " (" .. it.name .. ")" or it.name }
  end
  return table.move(app.triggers(), 1, #app.triggers(), #all + 1, all)
end

-- What there is to run under that name.
local function ready(name)
  local names = {}
  for _, it in ipairs(triggers()) do
    if it.name:lower() == trim(name):lower() or it.module == SCRIPTS and it.name:lower():match("^(.*)%.") == trim(name):lower() then return it end
    names[#names + 1] = it.name
  end
  error("There is nothing named \"" .. trim(name) .. "\" to run. " .. (#names > 0 and "There is: " .. table.concat(names, ", ") or "Nothing is ready yet: save a script first") .. ".", 0)
end

local function settle(job)
  job.module = nil
  if job.kind == "run" then
    local it = ready(job.text)
    job.text, job.module = it.name, it.module
  end
end

local function start(job)
  job.next = next_time(job.plan, app.clock())
  if job.status == "active" and job.next == "" then error("That time has already passed.", 0) end
end

local function add(given, by)
  if #jobs >= MOST then error("There are already " .. MOST .. " jobs. Remove some first.", 0) end
  return change(function()
    local job = { id = next_id, title = cut(text_of(given.title, "The name"):gsub("%s+", " "), 80), text = text_of(given.text, "What to do"), kind = kind_of(given.kind), plan = plan_of(given), status = "active", by = by, free = given.kind == "do" or nil }
    settle(job)
    start(job)
    next_id = next_id + 1
    jobs[#jobs + 1] = job
    return job
  end)
end

local WHEN = { "repeat", "time", "date", "days", "day_of_month", "every", "unit" }

-- `whole`: the plan is given in full, not only what changes.
local function set(id, new, whole)
  return change(function()
    local job = find(id)
    if new.title then job.title = cut(text_of(new.title, "The name"):gsub("%s+", " "), 80) end
    if new.text then job.text = text_of(new.text, "What to do") end
    if new.kind then job.kind = kind_of(new.kind) end
    if new.kind or new.text then settle(job) end
    if new.kind or new.text then job.free = job.kind == "do" or nil end
    if new.status then
      if new.status ~= "active" and new.status ~= "paused" then error("status must be active or paused", 0) end
      job.status = new.status
    end
    local plan, changed = {}, false
    for _, name in ipairs(WHEN) do
      plan[name] = new[name]
      if new[name] ~= nil then changed = true elseif not whole then plan[name] = job.plan[name] end
    end
    if changed then
      if not whole and new.time and not new.date then plan.date = nil end
      plan.kind = job.kind
      local old, now = job.plan, plan_of(plan)
      if now.from and old.every == now.every and old.unit == now.unit and old.time == now.time then now.from = old.from end
      job.plan = now
    end
    job.again = nil
    start(job)
    return job
  end)
end

local function remove(id)
  return change(function()
    local _, at = find(id)
    return table.remove(jobs, at)
  end)
end

-- ---- At its time

for _, job in ipairs(jobs) do
  if job.running then
    job.running, job.last, job.report = nil, job.running, "The app was closed before this was finished."
  end
end

local function time_for(job, now)
  if job.running then return nil end
  if job.again then return job.again <= now and job.was or nil end
  return job.status == "active" and (job.next or "") ~= "" and job.next <= now and job.next or nil
end

-- The one that waits longest. It is moved on to its next time as it is handed out, so nothing can run twice; and after a night
-- asleep it runs once, not once for each time that was missed.
local asked_for, outcomes = {}, {}  -- scripts to run at once, and how each went last
local function due(free)
  if #asked_for > 0 then
    local name = table.remove(asked_for, 1)
    return { id = 0, title = name, module = SCRIPTS, run = name }
  end
  local now, first, was = app.clock(), nil, nil
  local able = app.on("chat")
  for _, job in ipairs(jobs) do
    local time = time_for(job, now)
    if time and not job.again and job.plan["repeat"] ~= "once" and in_minutes(now) - in_minutes(time) > LATE then
      change(function() job.next = next_time(job.plan, now) end)
    elseif time and (job.kind ~= "do" or free and able) and (not was or time < was) then
      first, was = job, time
    end
  end
  if not first then return nil end
  change(function()
    first.was, first.again = was, nil
    if (first.next or "") <= now then first.next = next_time(first.plan, now) end
    if first.kind == "remind" then first.last, first.report = was, nil else first.running = was end
  end)
  if first.kind == "remind" then return { id = first.id, title = first.title, say = first.text } end
  if first.kind == "run" then return { id = first.id, title = first.title, module = first.module, run = first.text } end
  return { id = first.id, title = first.title, free = first.free, ask = ("[Scheduled job \"%s\", due %s. They are not in front of you now. Do this and report the outcome briefly.]\n%s"):format(first.title, was, first.text) }
end

-- How one went. `again`: nothing was done and it was not their wish, so it may be tried once more.
local function ended(id, end_)
  if id == 0 then
    outcomes[end_.title or ""] = cut(end_.text, 600)
    return
  end
  change(function()
    local job = find(id)
    local was = job.running or job.was or app.clock()
    job.running, job.last, job.report = nil, was, cut(end_.text, 600)
    if end_.again and in_minutes(app.clock()) - in_minutes(was) < LATE then
      job.again = later(app.clock(), AGAIN)
      job.report = "It did not work yet and is tried again: " .. job.report
    end
  end)
end

-- Something a module wants started once, at a time it worked out itself: {module, trigger, title, at}. The user has allowed it there.
local function plan(it)
  change(function()
    local job
    for _, other in ipairs(jobs) do
      if other.kind == "run" and other.module == it.module and other.text == it.trigger and other.plan["repeat"] == "once" then job = other end
    end
    if not job then
      if #jobs >= MOST then error("There are already " .. MOST .. " jobs. Remove some first.", 0) end
      job = { id = next_id, text = it.trigger, module = it.module, kind = "run", by = "module" }
      next_id = next_id + 1
      jobs[#jobs + 1] = job
    end
    job.title = cut(text_of(it.title, "The name"):gsub("%s+", " "), 80)
    job.plan = { ["repeat"] = "once", date = it.at:sub(1, 10), time = it.at:sub(12, 16) }
    job.status, job.next, job.again = "active", it.at:sub(1, 16), nil
  end)
end

-- ---- The page

local function blank()
  return { text = "", kind = "remind", ["repeat"] = "once", time = "", date = "", days = "", day_of_month = "", every = "", unit = "minutes" }
end

local new, edit = blank(), nil
local trouble, trouble_in

local function attempt(where, work, ...)
  local fine, given = pcall(work, ...)
  trouble, trouble_in = not fine and tostring(given) or nil, where
  return fine
end

-- The fields for `it`; whether Enter was pressed in one.
local function fields(ui, it, key)
  local done = false
  local function input(name, options)
    local enter
    it[name], enter = ui:input(key .. name, it[name], options)
    done = done or enter
  end
  local ready_now, kinds = triggers(), { { "remind", "Remind me" } }
  if it.kind == "run" then
    local names, known = {}, false
    for i, one in ipairs(ready_now) do
      names[i] = { one.name, one.title }
      known = known or one.name == it.text
    end
    if not known then table.insert(names, 1, { it.text, it.text == "" and "Choose…" or it.text }) end
    it.text = ui:choice(key .. "script", it.text, names, { width = 260 })
  else
    input("text", { hint = it.kind == "do" and "What should be done…" or "Remind me to…", most = 2000 })
  end
  if app.on("chat") or it.kind == "do" then kinds[#kinds + 1] = { "do", "Have it done" } end
  if #ready_now > 0 or it.kind == "run" then kinds[#kinds + 1] = { "run", "Run" } end
  if #kinds > 1 then
    local before = it.kind
    it.kind = ui:choice(key .. "kind", it.kind, kinds, { width = 190 })
    if before ~= it.kind and (before == "run" or it.kind == "run") then it.text = "" end
  end
  if it.kind == "do" and app.asks() then ui:text("It won't ask you again before it acts.", { small = true, tone = "muted" }) end
  ui:row(function()
    it["repeat"] = ui:choice(key .. "repeat", it["repeat"], REPEATS, { width = 120 })
    if it["repeat"] == "every" then
      input("every", { hint = "30", width = 42, most = 4 })
      it.unit = ui:choice(key .. "unit", it.unit, UNITS, { width = 100 })
    end
    if it["repeat"] ~= "every" or it.unit == "days" then input("time", { hint = "09:00", width = 58, most = 8 }) end
    if it["repeat"] == "once" then
      local enter
      it.date, enter = ui:day(key .. "date", it.date, { hint = "Day" })
      done = done or enter
    elseif it["repeat"] == "monthly" then input("day_of_month", { hint = "Day, 1 to 31", most = 2 }) end
  end)
  if it["repeat"] == "weekly" then
    -- As a row of days to press; the workdays are the start.
    local on = {}
    for name in (trim(it.days) == "" and not it.chose and "monday, tuesday, wednesday, thursday, friday" or it.days):gmatch("%a+") do on[name] = true end
    ui:row(function()
      for _, name in ipairs(WEEK) do
        if ui:button(big(name:sub(1, 2)), { main = on[name], help = big(name) }) then on[name], it.chose = not on[name], true end
      end
    end)
    local names = {}
    for _, name in ipairs(WEEK) do if on[name] then names[#names + 1] = name end end
    it.days = table.concat(names, ", ")
  end
  if trouble and trouble_in == key then ui:text(trouble, { tone = "danger" }) end
  return done
end

local function name_of(text)
  return cut(trim(text):gsub("%s+", " "), 60)
end

local function editor(ui)
  ui:card(function()
    local enter = fields(ui, edit, "edit-")
    ui:row(function()
      if ui:button("Save", { main = true }) or enter then
        local given = {}
        for name, value in pairs(edit) do given[name] = value end
        given.id, given.before, given.chose = nil, nil, nil
        if edit.text ~= edit.before then given.title = name_of(edit.text) end
        if attempt("edit-", set, edit.id, given, true) then edit = nil end
      end
      if ui:button("Cancel") then edit, trouble = nil, nil end
    end)
  end)
end

local blocked = {}  -- the scripts that are not allowed, by name

local function row(ui, job)
  if edit and edit.id == job.id then return editor(ui) end
  local ahead = (job.next or "") ~= ""
  local active = job.status == "active"
  ui:row(function()
    if ahead and ui:tick(active, nil, { help = active and "Pause" or "Go on" }) ~= active then
      attempt("list", set, job.id, { status = active and "paused" or "active" })
    end
    ui:column(function()
      ui:text(job.title, { tone = not (ahead and active) and "muted" or nil })
      local when = describe(job.plan)
      if job.running then when = "At work now"
      elseif not ahead then when = "Over"
      elseif not active then when = when .. ". Paused"
      elseif job.plan["repeat"] == "once" then when = big(spoken(job.next))
      else when = when .. ". Next " .. spoken(job.next) end
      ui:text(when, { small = true, tone = "muted" })
      if job.kind == "do" and not app.on("chat") then ui:text("Waits until LLM and Chat are on.", { small = true, tone = "danger" }) end
      if job.module == SCRIPTS and ahead and blocked[job.text] then ui:text("Waits: allow " .. job.text .. " under Scripts.", { small = true, tone = "danger" }) end
      if job.last then ui:text(big(spoken(job.last)) .. ": " .. (job.report or "reminded."), { small = true, tone = "muted" }) end
    end)
  end, function()
    if ui:button("Edit", { plain = true, tone = "muted" }) then
      edit = blank()
      for name, value in pairs(job.plan) do edit[name] = tostring(value) end
      if job.plan.every_minutes then edit["repeat"], edit.every = "every", tostring(job.plan.every_minutes) end
      edit.id, edit.text, edit.before, edit.kind = job.id, job.text, job.text, job.kind
      ui:focus("edit-text")
    end
    if ui:button("×", { plain = true, tone = "muted", help = "Remove" }) then attempt("list", remove, job.id) end
  end)
end

local function sorted()
  local ahead, over = {}, {}
  for _, job in ipairs(jobs) do
    local list = ((job.next or "") ~= "" or job.running or job.again) and ahead or over
    list[#list + 1] = job
  end
  table.sort(ahead, function(a, b) return (a.next or "") == (b.next or "") and a.id < b.id or (a.next or "") < (b.next or "") end)
  table.sort(over, function(a, b) return (a.last or "") == (b.last or "") and a.id > b.id or (a.last or "") > (b.last or "") end)
  return ahead, over
end

local looking, shown, sure = "", nil, nil  -- the words searched for; the script that is open: {name, text}; the one to delete

local function script_row(ui, it)
  local open = shown and shown.name == it.name
  ui:row(function()
    ui:column(function()
      ui:text(it.name)
      if it.about ~= "" then ui:text(it.about, { small = true, tone = "muted" }) end
      if not it.allowed then ui:text("New or changed. It does not run until you allow it.", { small = true, tone = "danger" }) end
      if outcomes[it.name] then ui:text("Last run: " .. outcomes[it.name], { small = true, tone = "muted" }) end
    end)
  end, function()
    if it.allowed and ui:button("Start", { plain = true, tone = "muted" }) then asked_for[#asked_for + 1] = it.name end
    if ui:button(open and "Hide" or "Show", { plain = true, tone = "muted" }) then
      shown = nil
      if not open then attempt("scripts", function()
        local name, text = scripts.read(it.name)
        shown = { name = name, text = text }
      end) end
    end
    if ui:button(sure == it.name and "Delete?" or "×", { plain = true, tone = sure == it.name and "danger" or "muted", help = "Delete this script" }) then
      if sure == it.name then
        attempt("scripts", scripts.remove, it.name)
        sure = nil
      else sure = it.name end
    end
  end)
  if shown and shown.name == it.name then
    ui:card(function()
      ui:scroll("script", 220, function() ui:text(shown.text, { small = true }) end)
      if not it.allowed and ui:button("Allow", { main = true }) then
        if attempt("scripts", scripts.allow, shown.name, shown.text) then shown = nil end -- what was read is what is allowed
      end
    end)
  end
end

local function script_part(ui)
  local all, new_ones = scripts.list(), 0
  for _, it in ipairs(all) do if not it.allowed then new_ones = new_ones + 1 end end
  local label = "Scripts" .. (#all > 0 and " (" .. #all .. (new_ones > 0 and ", " .. new_ones .. " to allow" or "") .. ")" or "")
  ui:fold("scripts", label, function()
    if #all == 0 then ui:text(app.on("chat") and "None yet. Ask for one in Chat, or put your own into the folder." or "None yet. Put your own into the folder.", { small = true, tone = "muted" }) end
    for i, it in ipairs(all) do
      if app.has(it.name .. " " .. it.about, looking) then
        if i > 1 then ui:line() end
        script_row(ui, it)
      end
    end
    if trouble and trouble_in == "scripts" then ui:text(trouble, { tone = "danger" }) end
    ui:text(scripts.folder(), { small = true, tone = "muted" })
    if ui:button("Open the folder") then attempt("scripts", scripts.open) end
  end)
end

local function page(ui)
  blocked = {}
  for _, it in ipairs(scripts and scripts.list() or {}) do blocked[it.name] = not it.allowed or nil end
  local ahead, over = sorted()
  local function list(some)
    local first = true
    for _, job in ipairs(some) do
      if app.has(job.title .. " " .. job.text, looking) then
        if not first then ui:line() end
        first = false
        row(ui, job)
      end
    end
    if first and #some > 0 then ui:text("Nothing here has those words.", { small = true, tone = "muted" }) end
  end
  if #jobs > 6 or looking ~= "" then
    looking = ui:input("looking", looking, { hint = "Search…", most = 100 })
    ui:space()
  end
  if #ahead > 6 then ui:scroll("ahead", 330, function() list(ahead) end) else list(ahead) end
  if #ahead == 0 then ui:text(#over > 0 and "Nothing ahead." or "Nothing yet.", { tone = "muted" }) end
  if trouble and trouble_in == "list" then ui:text(trouble, { tone = "danger" }) end
  ui:space()
  ui:fold("new", "New", function()
    local enter = fields(ui, new, "new-")
    if ui:button("Add") or enter then
      new.title = name_of(new.text)
      for _, one in ipairs(new.kind == "run" and triggers() or {}) do
        if one.name == new.text then new.title = name_of(one.title) end
      end
      if attempt("new-", add, new, "user") then new = blank() end
      ui:focus("new-text")
    end
  end, { open = #jobs < 4 })
  if #over > 0 then
    ui:fold("over", "Over (" .. #over .. ")", function() list(over) end, { open = #over < 4 })
  end
  if scripts then script_part(ui) end
end

-- ---- The assistant's tools

local function plain(text)
  return trim(text):gsub("\u{2018}", "'"):gsub("\u{2019}", "'"):gsub("%s+", " "):lower()
end

-- Small models mix up ids. A change must name the job too, word for word, or nothing happens.
local function named(args)
  local job = find(math.tointeger(tonumber(args.id)))
  if plain(job.title) ~= plain(args.current_title) then
    error("nothing changed: id " .. job.id .. " is \"" .. job.title .. "\", not \"" .. tostring(args.current_title or "") .. "\". Check the list and call again with the right pair", 0)
  end
  return job
end

local OFTEN = { "every", "each", "daily", "weekly", "monthly", "hourly", "always", "regularly", "weekday", "weekdays", "mondays", "tuesdays", "wednesdays", "thursdays", "fridays", "saturdays", "sundays", "mornings", "afternoons", "evenings", "nights" }
local NIGHT = { "night", "tonight", "midnight", "morning", "early", "am" }

local function says(asked, words)
  local text = " " .. asked:lower():gsub("a%.m%.?", "am"):gsub("(%d)(am)%f[%A]", "%1 %2"):gsub("[^%w\128-\255:]+", " ") .. " "
  for _, word in ipairs(words) do
    if text:find(" " .. word .. " ", 1, true) then return true end
  end
  return text:match(" 0?[0-5]:%d%d ") ~= nil and words == NIGHT
end

-- What small models get wrong most: a repetition nobody asked for, and five in the morning. Only for words in English, as others
-- cannot be judged by these lists; and only once, so it can insist.
local doubted
local CHANGE = { "wear", "put", "change", "switch", "dress", "outfit", "clothes" }

-- What the app has ready that a reminder about to be made speaks of: the outfit it says to put on, or a script by its name.
local function meant(args, asked)
  if args.kind ~= "remind" or says(asked or "", { "remind", "reminder" }) then return end
  local text = plain(tostring(args.title or "") .. " " .. tostring(args.text or ""))
  for _, it in ipairs(triggers()) do
    local name = plain(it.name)
    local outfit = it.module == "wardrobe" and name:match("^wear (.*)$")
    if outfit and says(text .. " " .. (asked or ""), CHANGE) and text:find(outfit:gsub("s$", ""), 1, true) or not outfit and #name > 3 and text:find(name, 1, true) then return it.name end
  end
end

local function check(args, asked)
  local doubt
  local name = meant(args, asked)
  if name then
    doubt = "a reminder only reads its text out, and nothing happens. To have it really done then, kind is run, with the text " .. name
  elseif not asked or asked:find("[\128-\255]") then
    return
  elseif args["repeat"] and args["repeat"] ~= "once" and not says(asked, OFTEN) then
    doubt = "they did not say it should repeat, so repeat is probably once"
  elseif args.time and minutes(args.time) < 6 * 60 and not says(asked, NIGHT) then
    doubt = args.time .. " is in the night, so they probably mean the afternoon"
  end
  if not doubt and args.kind == "remind" then
    local text = plain(args.text)
    local first = text:match("^%a+") or ""
    local ask = ({ tell = true, say = true, summarize = true, summarise = true, list = true, read = true, give = true })[first]
    if text:find("?", 1, true) or ask or says(asked, { "tell me what", "tell me which", "tell me how", "tell me if", "sum up", "summarize", "summarise", "summary" }) then
      doubt = "kind remind only reads the text out, word for word. If you must find something out or tell them more then, kind is do, with the text as your instruction"
    end
  end
  if doubt and doubted ~= (asked or "") .. doubt then
    doubted = (asked or "") .. doubt
    error("nothing scheduled yet: " .. doubt .. ". Call it again, corrected, or unchanged if you are sure", 0)
  end
end

local function line(job)
  local when = job.status == "paused" and "paused" or (job.next or "") ~= "" and "next " .. job.next or "over"
  local text = ("[%d] %s | %s | %s | %s: %s"):format(job.id, job.title, describe(job.plan), when, job.kind, (cut(job.text, 300):gsub("%s+", " ")))
  if job.report then text = text .. " | last time: " .. cut(job.report, 200):gsub("%s+", " ") end
  return text
end

local KIND = { about = "remind: only reads a text out to them word for word, such as 'Take the washing in', and does nothing else. do: for everything you must find out, look up, sum up, write or decide at that time, such as telling them what is on a list. You are given the text then and carry it out. run: starts a script that is saved already, or what else is listed as there to run, without you.", enum = { "remind", "do", "run" } }
local TEXT = "For remind, what is said to them. For do, what you must do then, complete in itself: you will be given nothing else. For run, only its name, exactly as listed."
-- What they are asked before a job that acts by itself is made; reminders are not asked about.
local FREELY = "It may then run without asking."
-- The text of a script that waits to be allowed, if it does.
local function waiting(name)
  for _, it in ipairs(scripts and scripts.list() or {}) do
    if it.name == name and not it.allowed then return select(2, scripts.read(name)) end
  end
end
-- They were shown it whole and said yes: that allows the script too, exactly as it was shown.
local function allow_seen(name, seen)
  local text = waiting(name)
  if not text then return end
  local tail = FREELY .. "\n\n" .. text
  if not seen or seen:sub(-#tail) ~= tail then error(name .. " is new or has changed. They must first allow it in the Schedule tab, under Scripts.", 0) end
  scripts.allow(name, text)
end
local function leave(job, plan)
  if job.kind == "remind" or job.kind == "do" and not app.asks() or job.module == "wardrobe" then return nil end -- clothes harm nobody
  local text = job.kind == "run" and job.module == SCRIPTS and waiting(job.text)
  if text then return ("Schedule %s with the script %s, %s\nThe script is new or has changed, so here it is. %s\n\n%s"):format(job.title, job.text, describe(plan):lower(), FREELY, text) end
  local act = job.kind == "run" and "It runs then without asking." or "It may act then without asking."
  return ("Schedule %s, %s\n%s\n%s"):format(job.title, describe(plan):lower(), job.text, act)
end
local ID = { type = "integer", about = "The id shown in the list." }
local CURRENT = "The job's present title, copied exactly from the list. It must belong to that id."
local SCRIPT = "The script's name, exactly as listed."
local function lent()
  return scripts or error("there are no scripts here", 0)
end
local function when_args(args)
  args["repeat"] = { about = "once, unless they said every, each, daily or the like. A plain 'at five' is once. every is a timer, for every so many minutes, hours or days: give every and unit. weekdays is Monday to Friday: take it for what has to do with work, and daily only if weekends are meant too. weekly takes any chosen days.", enum = { "once", "every", "daily", "weekdays", "weekly", "monthly" } }
  args.time = "Leave out for every with minutes or hours. HH:MM, 24-hour, local time. Unless they said morning, 'at three' is 15:00 and 'at five' is 17:00."
  args.date = "Only for once: like 2026-12-24, taken from the calendar. Leave out for the next time the clock shows that time."
  args.days = "Only for weekly: such as monday, thursday."
  args.day_of_month = { type = "integer", about = "Only for monthly: 1 to 31." }
  args.every = { type = "integer", about = "Only for every: how many units lie between two runs, such as 2 for every 2 hours." }
  args.unit = { about = "Only for every.", enum = { "minutes", "hours", "days" } }
  return args
end

return {
  page = page,
  due = due,
  ended = ended,
  plan = plan,
  undo = function(what) scripts.take_back(what) end,
  look = function()
    local ahead, over = sorted()
    local lines = {}
    for _, job in ipairs(ahead) do lines[#lines + 1] = line(job) end
    for i = 1, math.min(#over, 5) do lines[#lines + 1] = line(over[i]) end
    local text = #lines > 0 and table.concat(lines, "\n") or "(none)"
    local all = {}
    for _, it in ipairs(scripts and scripts.list() or {}) do
      all[#all + 1] = it.name .. (it.about ~= "" and ": " .. it.about or "") .. (it.allowed and "" or " (not allowed yet: they are shown it and asked when you make a job for it or start it)") .. (outcomes[it.name] and " | last run: " .. cut(outcomes[it.name], 200):gsub("%s+", " ") or "")
    end
    if #all > 0 then text = text .. "\nScripts:\n" .. table.concat(all, "\n") end
    local more = {}
    for _, it in ipairs(app.triggers()) do more[#more + 1] = it.name .. (it.title ~= it.name and ": " .. it.title or "") end
    return #more > 0 and text .. "\nAlso there to run, like a script:\n" .. table.concat(more, "\n") or text
  end,
  tools = {
    { name = "job_add", about = "Schedule a reminder, or something you will do at a set time, once or repeatedly.",
      args = when_args({ title = "Short name.", kind = KIND, text = TEXT }), need = { "title", "kind", "text", "repeat" },
      leave = function(args, asked)
        check(args, asked)
        local it = kind_of(args.kind) == "run" and ready(args.text) or {}
        return leave({ kind = args.kind, title = text_of(args.title, "The name"), text = it.name or text_of(args.text, "What to do"), module = it.module }, plan_of(args))
      end,
      run = function(args, asked, seen)
        check(args, asked)
        local it = args.kind == "run" and ready(args.text)
        if it and it.module == SCRIPTS then allow_seen(it.name, seen) end
        local job = add(args, "assistant")
        return ("ok, job %d: %s, first at %s"):format(job.id, describe(job.plan), job.next), ("Scheduled: %s, %s"):format(job.title, job.plan["repeat"] == "once" and spoken(job.next) or big(describe(job.plan)))
      end },
    { name = "job_update", about = "Change, pause or resume a job. Pass only what changes.",
      args = when_args({ id = ID, current_title = CURRENT, title = "New title.", kind = KIND, text = "Replaces the text.", status = { about = "paused jobs do not run.", enum = { "active", "paused" } } }), need = { "id", "current_title" },
      leave = function(args, asked)
        local job = named(args)
        check(args, asked)
        if not args.kind and not args.text then return nil end
        local kind, text = kind_of(args.kind or job.kind), text_of(args.text or job.text, "What to do")
        local it = kind == "run" and ready(text) or {}
        return leave({ kind = kind, title = args.title or job.title, text = it.name or text, module = it.module }, job.plan)
      end,
      run = function(args, asked, seen)
        local job = named(args)
        check(args, asked)
        local it = (args.kind or args.text) and (args.kind or job.kind) == "run" and ready(args.text or job.text)
        if it and it.module == SCRIPTS then allow_seen(it.name, seen) end
        args.id, args.current_title = nil, nil
        if next(args) == nil then error("nothing to change", 0) end
        job = set(job.id, args)
        return "ok, now " .. line(job), "Job changed: " .. job.title .. (job.status == "paused" and ", paused" or ", next " .. spoken(job.next))
      end },
    { name = "job_remove", about = "Remove a job for good.", args = { id = ID, current_title = CURRENT }, need = { "id", "current_title" },
      run = function(args)
        local job = remove(named(args).id)
        return "ok, job " .. job.id .. " removed", "Job removed: " .. job.title
      end },
    { name = "script_save", about = "Write a script, or replace one. They see all of it and allow it.",
      args = { name = "A short file name in small letters, such as backup-photos or report.py.", about = "What it does, in one line.", script = "The whole script. Unless its name ends in .py or its first line names another program, it is bash (on Windows PowerShell)." }, need = { "name", "about", "script" },
      leave = function(args)
        local name, text = lent().draft(args.name or "", args.about or "", args.script or "")
        return "Save the script " .. name .. "?\n" .. FREELY .. "\n\n" .. text
      end,
      run = function(args)
        local name, change = lent().save(args.name or "", args.about or "", args.script or "")
        return "ok: " .. name .. " is saved. It has not run yet. For set times, make a job of kind run with the text " .. name .. ".", "Script saved: " .. name, change
      end },
    { name = "script_run", about = "Run a saved script now.", args = { name = SCRIPT }, need = { "name" },
      leave = function(args)
        local name = lent().read(args.name or "")
        local text = waiting(name)
        return text and "Start the script " .. name .. "?\nIt is new or has changed, so here it is. " .. FREELY .. "\n\n" .. text or nil
      end,
      run = function(args, _, seen)
        local name = lent().read(args.name or "")
        allow_seen(name, seen)
        asked_for[#asked_for + 1] = name
        return "ok: " .. name .. " starts now. The app itself tells them what it prints, so say only that it runs", "Started: " .. name
      end },
    { name = "script_read", about = "Get the text of a saved script.", args = { name = SCRIPT }, need = { "name" },
      run = function(args)
        local _, text = lent().read(args.name or "")
        return text
      end },
    { name = "script_remove", about = "Delete a script. Remove its job too.", args = { name = SCRIPT }, need = { "name" },
      run = function(args)
        local name, change = lent().remove(args.name or "")
        return "ok: " .. name .. " is deleted. If a job runs it, remove that too", "Script deleted: " .. name, change
      end },
  },
}
