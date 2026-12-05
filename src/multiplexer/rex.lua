local window_index = tonumber(rex.args.window)
local pane_index = tonumber(rex.args.pane)
-- Keys the sessions by ID, since rex encodes an empty list as an empty object
local sessions = {}
for _, session in ipairs(assert(rex.call("session.list")).sessions or {}) do
  local id = session.session_id
  local entry = { label = session.label, current = id == rex.session_id }
  local view = assert(rex.call("session.attach", { session_id = id })).view
  local window = window_index and (view.windows or {})[window_index]
  for _, layer in ipairs(window and window.layers or {}) do
    local block = layer.kind == "tiled" and (layer.blocks or {})[pane_index]
    if block then
      local title = assert(rex.call("block.method", {
        session_id = id,
        block_id = block.block_id,
        method = "title",
        args = {},
      }))
      entry.title = title.title
    end
  end
  sessions[id] = entry
end
return sessions
