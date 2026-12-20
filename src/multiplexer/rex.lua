local function block_method(session_id, block, method)
  return assert(rex.call("block.method", {
    session_id = session_id,
    block_id = block.block_id,
    method = method,
    args = {},
  }))
end

local function add_panes(entry, id, window, index)
  for _, layer in ipairs(window and window.layers or {}) do
    for _, block in ipairs(layer.blocks or {}) do
      if block.creator_name == "com.superlogical.terminal" then
        local fg = block_method(id, block, "process").foreground
        if fg then
          entry.panes = entry.panes or {}
          table.insert(entry.panes, {
            window = index,
            process = fg.name,
            title = block_method(id, block, "title").title,
          })
        end
      end
    end
  end
end

-- Keys the sessions by ID, since rex encodes an empty list as an empty object
local sessions = {}
for _, session in ipairs(assert(rex.call("session.list")).sessions or {}) do
  local id = session.session_id
  local entry = { name = session.label, current = id == rex.session_id }
  if rex.args.windows then
    local windows = assert(rex.call("session.attach", { session_id = id })).view.windows or {}
    for _, index in ipairs(rex.args.windows) do
      add_panes(entry, id, windows[index + 1], index)
    end
  end
  sessions[id] = entry
end
return sessions
