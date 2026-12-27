-- Expressions: which faces the figure has, how strong they are, and what the assistant is told of them. The app shows them (app.face).
local LEVELS = { { "1", "Subtle" }, { "2", "Normal" }, { "3", "Strong" } }
local kept = app.read() or {}
local level = tostring(kept.strength or "2")
if app.strength then app.strength(tonumber(level) or 2) end

local function buttons(ui, all)
  for from = 1, #all, 4 do
    ui:row(function()
      for i = from, math.min(from + 3, #all) do
        local it = all[i]
        if ui:button(it.name:sub(1, 1):upper() .. it.name:sub(2), { help = it.about }) then app.face(it.name) end
      end
    end)
  end
end

return {
  page = function(ui)
    local faces, gestures = app.faces()
    if #faces + #gestures == 0 then
      return ui:text("This look has no faces to make. Plain pictures cannot, and not every model has them.", { tone = "muted" })
    end
    ui:row(function()
      ui:text("Strength")
      local now = ui:choice("strength", level, LEVELS)
      if now ~= level then
        level = now
        app.write({ strength = level })
        app.strength(tonumber(level))
        app.face("smile")
      end
    end)
    ui:space()
    ui:text("Try one", { small = true, tone = "muted" })
    buttons(ui, faces)
    if #gestures > 0 then
      ui:space()
      buttons(ui, gestures)
    end
  end,
  look = function()
    local faces, gestures = app.faces()
    if #faces + #gestures == 0 then return end
    local lines = { "They see your face. To change it, begin a sentence with one of these words in square brackets; the word itself is neither shown nor said. The faces:" }
    for _, it in ipairs(faces) do lines[#lines + 1] = "[" .. it.name .. "] " .. it.about end
    if #gestures > 0 then
      lines[#lines + 1] = "And small movements of the head:"
      for _, it in ipairs(gestures) do lines[#lines + 1] = "[" .. it.name .. "] " .. it.about end
    end
    lines[#lines + 1] = "Use one when what you say carries that feeling, as someone of your character would: one who is reserved seldom, one who is lively often. Plain facts and routine answers need none. At most one or two in a reply, and never any other words in brackets."
    return table.concat(lines, "\n")
  end,
}
