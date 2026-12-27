-- Wardrobe: whole looks to change between. The files are the app's to handle (app.wardrobe); this is the page and the assistant's tool.
local wardrobe = app.wardrobe  -- nil while the module is only tried out
local ACROSS = 3

local name, trouble, told = "", nil, nil
local names, sure, gone = {}, nil, nil  -- names being changed, by id; the one to remove; the last that was

local function trim(text)
  return tostring(text or ""):match("^%s*(.-)%s*$")
end

local function attempt(act, ...)
  local all = table.pack(pcall(act, ...))
  trouble, told, gone, sure = nil, nil, nil, nil
  if not all[1] then trouble = tostring(all[2]) end
  return table.unpack(all, 1, all.n)
end

local function outfits()
  return wardrobe and wardrobe.list() or {}
end

local function wear(it)
  local before, kept = wardrobe.wear(it.id)
  return before, kept and "What was on show is now in the wardrobe as " .. kept .. "." or nil
end

-- Small models change at once although a time was named, and call it done. Asked once, so that it can insist.
local doubted
local function check(asked)
  if not asked or asked == doubted or not app.on("schedule") then return end
  local text = " " .. asked:lower() .. " "
  if text:find("%d:%d%d") or text:find("%d%s*[ap]%.?m") or text:find("tomorrow", 1, true) or text:find("every ", 1, true) or text:find(" at %d") then
    doubted = asked
    error("nothing changed yet: they named a time. For then, make a job with job_add: kind run, and as its text Wear and the outfit's name. Only if they want it now as well, call this again", 0)
  end
end

local function small(ui, text, tone)
  ui:text(text, { small = true, tone = tone or "muted" })
end

local function keep_part(ui, all)
  ui:card(function()
    if wardrobe.is_nikki() then
      ui:text("Nikki is not in the wardrobe.")
      if ui:button("Put back") then attempt(wardrobe.keep, "Nikki") end
      return
    end
    ui:text("This look is not in the wardrobe yet.")
    local enter, same
    name, enter = ui:input("name", name, { hint = "Name, such as Pajamas", most = 40 })
    for _, it in ipairs(all) do
      if it.name:lower() == trim(name):lower() and it.id ~= "nikki" then same = it end
    end
    if (ui:button(same and "Replace " .. same.name or "Keep", { main = true }) or enter and not same)
      and attempt(wardrobe.keep, name, same and same.id) then name = "" end
  end)
  ui:space()
end

local function page(ui)
  local all, worn = outfits(), false
  for _, it in ipairs(all) do worn = worn or it.worn end
  if wardrobe and not worn then keep_part(ui, all) end
  for first = 1, #all, ACROSS do
    ui:row(function()
      for at = first, math.min(first + ACROSS - 1, #all) do
        local it = all[at]
        if wardrobe.tile(it.id, it.name, it.worn) and not it.worn then
          local fine, _, news = attempt(wear, it)
          told = fine and news or nil
        end
      end
    end)
  end
  if trouble then ui:text(trouble, { tone = "danger" }) end
  if told then small(ui, told, false) end
  if worn then small(ui, "To add one, choose it under More, Look. Then come back here to keep it.") end
  if gone then
    local it = gone
    ui:row(function()
      small(ui, it.name .. " was removed.", false)
      if ui:button("Undo") then attempt(wardrobe.bring_back, it.id) end
    end)
  end
  if #all == 0 then return end
  ui:fold("edit", "Rename or remove", function()
    for i, it in ipairs(all) do
      if i > 1 then ui:line() end
      ui:row(function()
        if it.id == "nikki" then return ui:text(it.name) end
        local text, enter = ui:input("name" .. it.id, names[it.id] or it.name, { most = 40, width = 160 })
        names[it.id] = text ~= it.name and text or nil
        if trim(text) ~= it.name and (ui:button("Rename") or enter) and attempt(wardrobe.rename, it.id, text) then names[it.id] = nil end
      end, function()
        if sure ~= it.id then
          if ui:button("Remove") then sure = it.id end
          return
        end
        if ui:button("Yes, remove", { tone = "danger" }) and attempt(wardrobe.remove, it.id) then
          names[it.id], gone = nil, it
        end
        if ui:button("No") then sure = nil end
      end)
    end
  end)
end

return {
  page = page,
  look = function()
    local all, now = {}, "a look that is not in the wardrobe"
    for _, it in ipairs(outfits()) do
      all[#all + 1] = it.name
      if it.worn then now = it.name end
    end
    return "On show now: " .. now .. "\nOutfits: " .. table.concat(all, ", ")
  end,
  undo = function(what) wardrobe.wear(what.id) end,
  tools = {
    { name = "wardrobe_wear", about = "Change into another outfit, which also changes the colours of the panel.",
      args = { outfit = "Its name, exactly as listed." }, need = { "outfit" },
      run = function(args, asked)
        if not wardrobe then error("there is no wardrobe here", 0) end
        local it = wardrobe.find(args.outfit or "")
        check(asked)
        if it.worn then return "nothing changed: " .. it.name .. " is on show already" end
        local before, news = wear(it)
        return "ok, now on show: " .. it.name .. (news and ". " .. news or ""), "Changed into " .. it.name .. (news and ". " .. news or ""), before and { id = before }
      end },
  },
}
