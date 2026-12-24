local kept = app.read() or {}

local function glasses()
  return kept.day == app.date(0) and kept.glasses or 0
end

local function drink(count)
  kept = { day = app.date(0), glasses = math.max(0, glasses() + count) }
  app.write(kept)
end

return {
  page = function(ui)
    ui:title(glasses() .. " glasses today")
    ui:row(function()
      if ui:button("One more", { main = true }) then drink(1) end
      if glasses() > 0 and ui:button("One less") then drink(-1) end
    end)
  end,

  look = function() return glasses() .. " glasses today" end,

  tools = {
    { name = "drink", about = "Counts glasses of water.", args = { count = { type = "integer", about = "how many" } }, need = { "count" },
      run = function(args)
        drink(math.tointeger(args.count) or error("count must be a whole number", 0))
        return "ok, " .. glasses() .. " glasses today", "Counted: " .. args.count
      end },
  },
}
