-- Tasks: {id, title, note, due, status, by, created, updated}. A status is open, doing, done or dropped.
local kept = app.read() or {}
local tasks = kept.tasks or {}
local next_id = kept.next or 1

local DAYS = { "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun" }
local MONTHS = { "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec" }

local function trim(text)
  return (text or ""):match("^%s*(.-)%s*$")
end

-- "2026-12-24", "today", "tomorrow", "fri" (the next one), "+3", or nothing.
local function day(text)
  text = trim(text):lower()
  if text == "" then return "" end
  if app.days(text) then return text end
  if text == "today" then return (app.date(0)) end
  if text == "tomorrow" then return (app.date(1)) end
  local ahead = text:match("^%+(%d%d?%d?)$")
  if ahead then return (app.date(tonumber(ahead))) end
  if #text >= 3 and text:match("^%a+$") then
    local names = { "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday" }
    for number, name in ipairs(names) do
      if name:sub(1, #text) == text then
        local _, now = app.date(0)
        return (app.date((number - now - 1) % 7 + 1))
      end
    end
  end
  error("I don't know the day \"" .. text .. "\". Write it like 2026-12-24, tomorrow, fri or +3.", 0)
end

local function spoken(due)
  local ahead = app.days(due)
  if not ahead then return due end
  if ahead == 0 then return "today" end
  if ahead == 1 then return "tomorrow" end
  if ahead == -1 then return "yesterday" end
  local _, weekday = app.date(ahead)
  local year, month, number = due:match("(%d+)-(%d+)-(%d+)")
  local text = DAYS[weekday] .. " " .. tonumber(number) .. " " .. MONTHS[tonumber(month)]
  return year == app.date(0):sub(1, 4) and text or text .. " " .. year
end

local function save()
  app.write({ next = next_id, tasks = tasks })
end

-- Changes the list and keeps it, or leaves it as it was.
local function change(work)
  local before, id = {}, next_id
  for i, task in ipairs(tasks) do
    before[i] = {}
    for key, value in pairs(task) do before[i][key] = value end
  end
  local fine, given = pcall(function()
    local given = work()
    save()
    return given
  end)
  if not fine then
    tasks, next_id = before, id
    error(given, 0)
  end
  return given
end

local function title_of(text)
  text = trim(text)
  if text == "" then error("A task needs a name.", 0) end
  return text
end

local function add(given, by)
  return change(function()
    local task = { id = next_id, title = title_of(given.title), note = trim(given.note), due = day(given.due), status = "open", by = by, created = app.now(), updated = app.now() }
    next_id = next_id + 1
    tasks[#tasks + 1] = task
    return task
  end)
end

local function find(id)
  for _, task in ipairs(tasks) do
    if task.id == id and task.status ~= "dropped" then return task end
  end
  error("There is no task " .. tostring(id) .. ".", 0)
end

local STATUSES = { open = true, doing = true, done = true, dropped = true }

local function set(id, new)
  return change(function()
    local task = find(id)
    if new.status and not STATUSES[new.status] then error("status must be open, doing, done or dropped", 0) end
    if new.title then task.title = title_of(new.title) end
    if new.note then task.note = trim(new.note) end
    if new.due then task.due = day(new.due) end
    task.status = new.status or task.status
    task.updated = app.now()
    return task
  end)
end

local function sorted()
  local live, done = {}, {}
  for _, task in ipairs(tasks) do
    if task.status == "done" then done[#done + 1] = task
    elseif task.status ~= "dropped" then live[#live + 1] = task end
  end
  local function key(task) return (task.due or "") == "" and "9999" or task.due end
  table.sort(live, function(a, b) return key(a) == key(b) and a.id < b.id or key(a) < key(b) end)
  table.sort(done, function(a, b) return a.updated == b.updated and a.id > b.id or a.updated > b.updated end)
  return live, done
end

-- What the page is in the middle of.
local new = { title = "", due = "" }
local edit      -- the task being changed: {id, title, due, note}
local trouble   -- the last thing that went wrong
local removed   -- can be brought back
local looking = ""

local function attempt(work, ...)
  local fine, given = pcall(work, ...)
  trouble = not fine and tostring(given) or nil
  return fine
end

local function editor(ui)
  ui:card(function()
    local _, enter, entered
    edit.title, enter = ui:input("edit-title", edit.title, { hint = "What to do", most = 200 })
    edit.note = ui:input("edit-note", edit.note, { hint = "Details", lines = 2, most = 2000 })
    edit.due, entered = ui:day("edit-due", edit.due, { hint = "Day: fri, +3" })
    ui:row(function()
      if ui:button("Save", { main = true }) or enter or entered then
        if attempt(set, edit.id, { title = edit.title, due = edit.due, note = edit.note }) then edit = nil end
      end
      if ui:button("Cancel") then edit, trouble = nil, nil end
    end)
  end)
end

local function row(ui, task)
  if edit and edit.id == task.id then return editor(ui) end
  local done = task.status == "done"
  ui:row(function()
    if ui:tick(done, nil, { round = true, help = done and "Not done after all" or "Done" }) ~= done then
      if attempt(set, task.id, { status = done and "open" or "done" }) and not done then app.face("smile") end
    end
    ui:column(function()
      ui:text(task.title, { strike = done, tone = done and "muted" or nil })
      if (task.due or "") ~= "" and not done then
        local late = app.days(task.due) or 0
        ui:text((late < 0 and "Overdue: " or "") .. spoken(task.due), { small = true, tone = late < 0 and "danger" or "muted" })
      end
      if (task.note or "") ~= "" and not done then ui:text(task.note, { small = true, tone = "muted" }) end
    end)
  end, function()
    if not done and ui:button("Edit", { plain = true, tone = "muted" }) then
      edit = { id = task.id, title = task.title, due = task.due, note = task.note }
      ui:focus("edit-title")
    end
    if ui:button("×", { plain = true, tone = "muted", help = "Remove" }) and attempt(set, task.id, { status = "dropped" }) then removed = task.id end
  end)
end

local function list(ui, some)
  local first = true
  for _, task in ipairs(some) do
    if app.has(task.title .. " " .. (task.note or ""), looking) then
      if not first then ui:line() end
      first = false
      row(ui, task)
    end
  end
  if first and #some > 0 then ui:text("Nothing here has those words.", { small = true, tone = "muted" }) end
end

local function form(ui)
  local enter, entered, add_it
  new.title, enter = ui:input("title", new.title, { hint = "New task…", most = 200 })
  ui:row(function()
    new.due, entered = ui:day("due", new.due, { hint = "Day: fri, +3" })
    add_it = ui:button("Add")
  end)
  if enter or entered or add_it then
    if attempt(add, new, "user") then new = { title = "", due = "" } end
    ui:focus(trouble and trim(new.title) ~= "" and "due" or "title")
  end
  if trouble then ui:text(trouble, { tone = "danger" }) end
end

local function page(ui)
  local live, done = sorted()
  if #live + #done > 8 or looking ~= "" then
    looking = ui:input("looking", looking, { hint = "Search…", most = 100 })
    ui:space()
  end
  if #live > 7 then ui:scroll("live", 400, function() list(ui, live) end) else list(ui, live) end
  if #live == 0 then ui:text(#done > 0 and "All done." or "Nothing yet.", { tone = "muted" }) end
  if removed then
    local gone
    for _, task in ipairs(tasks) do gone = task.id == removed and task.status == "dropped" and task or gone end
    if gone then
      ui:row(function()
        ui:text("Removed: " .. gone.title, { small = true, tone = "muted" })
      end, function()
        if ui:button("Undo", { plain = true }) then
          attempt(change, function()
            for _, task in ipairs(tasks) do if task.id == removed then task.status = "open" end end
          end)
          removed = nil
        end
      end)
    end
  end
  ui:space()
  form(ui)
  if #done > 0 then
    ui:space()
    ui:fold("done", "Done (" .. #done .. ")", function()
      local some = looking == "" and table.move(done, 1, math.min(#done, 50), 1, {}) or done
      if #some > 7 then ui:scroll("over", 330, function() list(ui, some) end) else list(ui, some) end
      if #some < #done then ui:text("and " .. #done - #some .. " before; search finds them too", { small = true, tone = "muted" }) end
    end)
  end
end

local function line(task)
  local text = "[" .. task.id .. "] " .. task.status .. ": " .. task.title
  if (task.due or "") ~= "" then text = text .. " | due " .. task.due end
  if (task.note or "") ~= "" then text = text .. " | note: " .. task.note:gsub("%s+", " ") end
  return text
end

local function plain(text)
  return trim(tostring(text or "")):gsub("\u{2018}", "'"):gsub("\u{2019}", "'"):gsub("%s+", " "):lower()
end

-- Small models mix up ids. A change must name the task too, word for word, or nothing happens.
local function same(task, claimed)
  if plain(task.title) ~= plain(claimed) then
    error("nothing changed: id " .. task.id .. " is \"" .. task.title .. "\", not \"" .. tostring(claimed or "") .. "\". Check the list and call again with the right pair", 0)
  end
end

local function kind(args, names)
  for _, name in ipairs(names) do
    if args[name] ~= nil and type(args[name]) ~= "string" then error(name .. " must be a text", 0) end
  end
end

local DUE = "2026-12-24, taken from the calendar. Empty for none."
local DID = { done = "Finished", dropped = "Dropped", doing = "Started", open = "Reopened" }

return {
  page = page,
  look = function()
    local live, done = sorted()
    local lines = {}
    for _, task in ipairs(live) do lines[#lines + 1] = line(task) end
    for i = 1, math.min(#done, 10) do lines[#lines + 1] = line(done[i]) end
    return #lines > 0 and table.concat(lines, "\n") or "(none)"
  end,
  tools = {
    { name = "task_add", about = "Put a new task on the list.",
      args = { title = "Short, starting with a verb.", note = "Details, if any.", due = DUE }, need = { "title" },
      run = function(args)
        kind(args, { "title", "note", "due" })
        for _, task in ipairs((sorted())) do
          if plain(task.title) == plain(args.title) then error("nothing added: it is already on the list as id " .. task.id, 0) end
        end
        local task = add(args, "assistant")
        local more = task.due ~= "" and ". That alone reminds them of nothing. If they asked for a reminder, " .. (app.on("schedule") and "make a job for it as well" or "tell them that you cannot") or ""
        return "ok, task " .. task.id .. " added" .. more, "Added: " .. task.title .. (task.due ~= "" and ", " .. spoken(task.due) or "")
      end },
    { name = "task_update", about = "Change a task: its status, title, note or due date. Pass only what changes.",
      args = {
        id = { type = "integer", about = "The id shown in the list." },
        current_title = "The task's present title, copied exactly from the list. It must belong to that id.",
        status = { about = "dropped means it will not be done.", enum = { "open", "doing", "done", "dropped" } },
        title = "New title.", note = "Replaces the whole note.", due = DUE,
      }, need = { "id", "current_title" },
      run = function(args)
        kind(args, { "current_title", "status", "title", "note", "due" })
        local task = find(math.tointeger(tonumber(args.id)))
        same(task, args.current_title)
        if not (args.status or args.title or args.note or args.due) then error("nothing to change", 0) end
        task = set(task.id, args)
        return "ok, now " .. line(task), (DID[args.status] or "Changed") .. ": " .. task.title .. (args.due and args.due ~= "" and ", " .. spoken(task.due) or "")
      end },
  },
}
