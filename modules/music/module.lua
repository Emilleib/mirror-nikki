-- Music: the players that are open on this computer. The app reaches them (app.music); this is the page and the assistant's tool.
local music = app.music  -- nil while the module is only tried out
local DONE = { play = "Playing", pause = "Paused", next = "Skipped", previous = "Went back" }
local trouble

local function title_of(it)
  return it.title ~= "" and it.title or "Something without a title"
end

local function press(it, what)
  local fine, err = pcall(music.act, it.id, what)
  trouble = not fine and (it.name .. ": " .. tostring(err)) or nil
end

local function player(ui, it)
  ui:card(function()
    ui:text(title_of(it))
    ui:text((it.by ~= "" and it.by .. " · " or "") .. it.name, { small = true, tone = "muted" })
    ui:row(function()
      if it.can.previous and ui:button("Previous") then press(it, "previous") end
      local what = it.playing and "pause" or "play"
      if it.can[what] and ui:button(it.playing and "Pause" or "Play", { main = true }) then press(it, what) end
      if it.can.next and ui:button("Next") then press(it, "next") end
    end)
  end)
end

local function page(ui)
  if not music then return end
  local fine, all = pcall(music.players, false)
  if not fine then return ui:text(tostring(all), { tone = "danger" }) end
  for i, it in ipairs(all) do
    if i > 1 then ui:space() end
    player(ui, it)
  end
  if #all == 0 then
    trouble = nil
    ui:text("Nothing is playing. Start something in a player or a browser, and it shows up here.", { tone = "muted" })
  end
  if trouble then ui:text(trouble, { tone = "danger" }) end
end

-- The ones that are meant: the named one, or without a name every one that plays (to pause), or the first (it plays, or played last).
local function meant(all, action, name)
  if name and name:match("%S") then
    local names = {}
    for _, it in ipairs(all) do
      if app.has(it.name, name) then return { it } end
      names[#names + 1] = it.name
    end
    error("there is no player " .. name .. ". There is: " .. table.concat(names, ", "), 0)
  end
  if action ~= "pause" then return { all[1] } end
  local some = {}
  for _, it in ipairs(all) do
    if it.playing then some[#some + 1] = it end
  end
  return some
end

return {
  page = page,
  look = function()
    if not music then return end
    local fine, all = pcall(music.players, true)
    if not fine then return "The players cannot be seen now." end
    if #all == 0 then return "No player is open." end
    local lines = {}
    for i, it in ipairs(all) do
      lines[i] = ("%s, %s: %q%s"):format(it.name, it.playing and "playing" or "paused", title_of(it), it.by ~= "" and (" by %q"):format(it.by) or "")
    end
    return table.concat(lines, "\n")
  end,
  tools = {
    { name = "music_control", about = "Press a button of the music or video player that is open: play goes on with what is paused.",
      args = { action = { type = "string", enum = { "play", "pause", "next", "previous" }, about = "Which button." },
        player = "The name of the player as listed, only if they named one." }, need = { "action" },
      run = function(args)
        if not music then error("no player can be reached here", 0) end
        local action = tostring(args.action or "")
        if not DONE[action] then error("action is play, pause, next or previous", 0) end
        local all = music.players(true)
        if #all == 0 then error("no player is open. They have to start one first", 0) end
        local some, names = meant(all, action, args.player), {}
        if #some == 0 then return "nothing changed: nothing is playing" end
        if action == "play" and some[1].playing then return "nothing changed: " .. some[1].name .. " is playing already" end
        if action == "pause" and not some[1].playing then return "nothing changed: " .. some[1].name .. " is paused already" end
        for i, it in ipairs(some) do
          if not it.can[action] then error(it.name .. " does not offer " .. action .. " now", 0) end
          music.act(it.id, action)
          names[i] = it.name
        end
        local which = table.concat(names, " and ")
        return "ok, " .. action .. ": " .. which .. ((action == "next" or action == "previous") and ". What plays now is not known yet." or ""), DONE[action] .. ": " .. which
      end },
  },
}
