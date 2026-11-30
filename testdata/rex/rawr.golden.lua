-- Written by rawr <version>. rawr setup rex rewrites it.
local bin = "/opt/rawr/bin/rawr"
local actions = {
  {
    path = { "resume" },
    name = "rawr_resume",
    title = "Resume a Claude session by its ID, with no terminal: in the pane that recorded it when its shell waits at its prompt, else in a new tab",
    description = "Resume a Claude session by its ID, with no terminal: in the pane that recorded it when its shell waits at its prompt, else in a new tab.\n\nThe pane gets the command only while its own shell is in the foreground; a pane that runs a program is never typed into. A new tab takes no focus unless `--show` asks for it. A session that a running Claude holds is refused. Without a session, in a terminal, it opens this pane's stand-in, as `rawr --startup` does. With `--all`, it resumes the newest session of every pane that has one, each in its own pane, and opens no tab.",
    args = { session = "string?", pane = "string?", tab = "boolean?", show = "boolean?", all = "boolean?" },
  },
  {
    path = { "status" },
    name = "rawr_status",
    title = "List each Rex pane that has a Claude session, and what its Claude is doing",
    description = "List each Rex pane that has a Claude session, and what its Claude is doing.\n\nThe word comes from the status Claude Code reports to Rex: Working, Needs input, Idle, Failed, or Stopped when the pane has no Claude running. The title and folder are the pane's newest session's.",
    args = {},
  },
  {
    path = { "held" },
    name = "rawr_held",
    title = "List every session that a pane index holds, newest first in each pane",
    description = "List every session that a pane index holds, newest first in each pane.\n\nEach row names the session, the pane that recorded it by block ID, and its transcript. It reads only rawr's state folder and calls no Rex server, so it works while Rex is down. A tool that prunes Claude Code's session files calls it to keep these sessions.",
    args = {},
  },
}

-- The fixed part of rawr.lua. rawr setup rex writes `bin` and `actions`
-- above it, from rawr's Clap command tree.
local probe = io.open(bin, "r")
if not probe then return end
probe:close()

local function run(path, ctx, args)
  local argv = { bin }
  for _, word in ipairs(path) do argv[#argv + 1] = word end
  for _, word in ipairs({ "--input", "-", "--input-format", "json", "--format", "json" }) do
    argv[#argv + 1] = word
  end
  local input = next(args or {}) == nil and "{}" or rex.json.encode(args)
  local r, err = rex.exec(argv, {
    stdin = input,
    env = { REX_SESSION = ctx.session_id or false, REX_BLOCK = ctx.block_id or false },
  })
  if not r then error(err, 0) end
  if not r.ok then
    -- A result that exits non-zero, such as a partly failed resume --all,
    -- is on stdout and leaves stderr empty.
    if r.stderr == nil or r.stderr == "" then error(r.stdout, 0) end
    local ok, body = pcall(rex.json.decode, r.stderr)
    if ok and type(body) == "table" and type(body.error) == "table" then
      local message = type(body.error.message) == "string" and body.error.message or r.stderr
      local causes = type(body.error.causes) == "table" and body.error.causes or {}
      for _, cause in ipairs(causes) do
        message = message .. ": " .. tostring(cause)
      end
      local problems = type(body.error.problems) == "table" and body.error.problems or {}
      for _, problem in ipairs(problems) do
        if type(problem) == "table" then
          message = message .. "\n" .. tostring(problem.field or "") .. ": " .. tostring(problem.message)
        end
      end
      error(message, 0)
    end
    error(r.stderr, 0)
  end
  return rex.json.decode(r.stdout)
end

for _, action in ipairs(actions) do
  rex.action{
    name = action.name,
    title = action.title,
    description = action.description,
    args = action.args,
    run = function(ctx, args) return run(action.path, ctx, args) end,
  }
end
