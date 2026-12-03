-- Written by rawr <version>. rawr setup rex rewrites it.
local bin = "/opt/rawr/bin/rawr"
local actions = {
  {
    path = { "resume" },
    name = "rawr_resume",
    title = "Resume a Claude session by its ID, with no terminal: in the pane that recorded it, else in a new tab",
    description = "Resume a Claude session by its ID, with no terminal: in the pane that recorded it, else in a new tab.\n\nThe pane takes the resume when its own shell is in the foreground, where rawr types the command, or when a rawr window runs in it, such as a stand-in, which replaces itself with `claude --resume`. A pane that runs another program is never typed into. A new tab opens in that pane's Rex session, or, when no pane has the session, in the caller's, from `REX_SESSION`, and takes no focus unless `--show` asks for it. A session that a running Claude has open is refused. Without a session, in a terminal, it opens this pane's stand-in, as `rawr --startup` does. With `--all`, it resumes the newest session of every pane that has one, each in its own pane, and opens no tab.",
    args = { session = "string?", pane = "string?", tab = "boolean?", show = "boolean?", all = "boolean?" },
  },
  {
    path = { "status" },
    name = "rawr_status",
    title = "List each Rex pane that has a Claude session, and what its Claude is doing",
    description = "List each Rex pane that has a Claude session, and what its Claude is doing.\n\nThe word comes from the status Claude Code reports to Rex: Working, Needs input, Idle, Failed, or Stopped when the pane has no Claude running. The title and folder are the pane's newest session's.\n\nWith `--sessions`, it lists every session the panes recorded, running or stopped, newest first in each pane. Each row names the session, the pane that recorded it by block ID, and its transcript. It reads only rawr's state folder and calls no Rex server, so it works while Rex is down. A tool that prunes Claude Code's session files calls it to keep these sessions.",
    args = { sessions = "boolean?" },
  },
  {
    path = { "go" },
    name = "rawr_go",
    title = "Show the pane that recorded a Claude session, in the Rex app",
    description = "Show the pane that recorded a Claude session, in the Rex app.\n\nIt does what `g` does in the rawr app: it brings the pane's window into view, undoing a zoom over the pane and drawing its floating layer, and asks the Rex app to show it, which needs Remote Control turned on in the app. It needs no rawr window, and it resumes nothing. A session that no pane recorded fails. The output names the session, its Rex session and its block.",
    args = { session = "string" },
  },
  {
    path = { "search" },
    name = "rawr_search",
    title = "Search every Claude session, as the app's search box does",
    description = "Search every Claude session, as the app's search box does.\n\nA session matches when its prompts, title, folder or ID have every word, in any case. With `--pane`, that pane's own sessions come first. Every other match follows, newest first, then the sessions whose transcript has every word though no prompt or title does. Each row shows the title, the folder, the line that matched and the session ID that `rawr resume`, `rawr go` and `rawr show` take. It reads only Claude Code's files and rawr's state folder, and calls no Rex server.",
    args = { words = "array", pane = "string?" },
  },
  {
    path = { "show" },
    name = "rawr_show",
    title = "Show what the app's session panel shows for a session",
    description = "Show what the app's session panel shows for a session.\n\nIt prints the title, folder, model, branch, pull requests, start and last activity, prompts and replies, tokens out, sub-agents, tasks, last prompt, the files the session changed and the files it read with how often, and the transcript's path, all read from the transcript as the app reads it. `--format json` gives each as a field; `open <path>` opens a file from the lists. It reads only Claude Code's files and rawr's state folder, and calls no Rex server.",
    args = { session = "string" },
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
