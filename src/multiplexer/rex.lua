-- Keys the sessions by ID, since rex encodes an empty list as an empty object
local sessions = {}
for _, session in ipairs(assert(rex.call("session.list")).sessions or {}) do
  local id = session.session_id
  local entry = { label = session.label, current = id == rex.session_id }
  local view = assert(rex.call("session.attach", { session_id = id })).view
  for _, window in ipairs(view.windows or {}) do
    for _, layer in ipairs(window.layers or {}) do
      for _, block in ipairs(layer.blocks or {}) do
        if block.label == rex.args.agent then
          local title = assert(rex.call("block.method", {
            session_id = id,
            block_id = block.block_id,
            method = "title",
            args = {},
          }))
          entry.title = title.title
        end
      end
    end
  end
  sessions[id] = entry
end
return sessions
