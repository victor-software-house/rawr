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
