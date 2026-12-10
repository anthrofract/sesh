local repo_window = tonumber(rex.args.repo_window)
local repo_pane = tonumber(rex.args.repo_pane)
local dir_window = tonumber(rex.args.dir_window)
local dir_pane = tonumber(rex.args.dir_pane)
local same_agent = repo_window == dir_window and repo_pane == dir_pane

local function pane_title(session_id, view, window_index, pane_index)
  local window = window_index and (view.windows or {})[window_index]
  for _, layer in ipairs(window and window.layers or {}) do
    local block = layer.kind == "tiled" and (layer.blocks or {})[pane_index]
    if block then
      return assert(rex.call("block.method", {
        session_id = session_id,
        block_id = block.block_id,
        method = "title",
        args = {},
      })).title
    end
  end
end

-- Keys the sessions by ID, since rex encodes an empty list as an empty object
local sessions = {}
for _, session in ipairs(assert(rex.call("session.list")).sessions or {}) do
  local id = session.session_id
  local entry = { label = session.label, current = id == rex.session_id }
  if repo_window or dir_window then
    local view = assert(rex.call("session.attach", { session_id = id })).view
    entry.repo_title = pane_title(id, view, repo_window, repo_pane)
    entry.dir_title = same_agent and entry.repo_title
      or pane_title(id, view, dir_window, dir_pane)
  end
  sessions[id] = entry
end
return sessions
