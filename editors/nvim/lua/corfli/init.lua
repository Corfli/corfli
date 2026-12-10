-- Corfli in Neovim: formatting with `corfli fmt`, errors from `corfli
-- check` shown where they are, and commands for building, running and
-- testing. Settings (set them before a .cfl file opens):
--   vim.g.corfli_cmd = "corfli"            the corfli program
--   vim.g.corfli_format_on_save = false    don't format when saving
--   vim.g.corfli_check_on_save = false     don't check when saving
--   vim.g.corfli_no_mappings = true        no <localleader> keys

local M = {}

local ns = vim.api.nvim_create_namespace("corfli")

local function opt(name, default)
  local v = vim.g["corfli_" .. name]
  if v == nil then
    return default
  end
  return v
end

local function cmd()
  return opt("cmd", "corfli")
end

local function notify(msg, level)
  vim.notify(msg, level or vim.log.levels.INFO, { title = "corfli" })
end

local function have_corfli()
  if vim.fn.executable(cmd()) == 1 then
    return true
  end
  notify("can't find `" .. cmd() .. "`; install corfli or set vim.g.corfli_cmd", vim.log.levels.ERROR)
  return false
end

--- The project a file is in: the folder with corfli.toml above it, or nil.
function M.root(file)
  local dir = vim.fs.dirname(vim.fs.normalize(file ~= "" and file or vim.fn.getcwd() .. "/x"))
  local found = vim.fs.find("corfli.toml", { upward = true, path = dir })[1]
  return found and vim.fs.dirname(found) or nil
end

--- Where a command runs and what it's given: the project, or the file.
local function target(buf)
  local file = vim.api.nvim_buf_get_name(buf or 0)
  local root = M.root(file)
  if root then
    return root, {}
  end
  if file == "" then
    return vim.fn.getcwd(), {}
  end
  return vim.fs.dirname(file), { vim.fs.basename(file) }
end

-- ---------- formatting ----------

--- Formats the buffer with `corfli fmt` (it only moves whitespace). The
--- buffer is formatted as it is, saved or not. Returns false if corfli
--- didn't format it (it has errors).
function M.format(buf, quiet)
  buf = buf or vim.api.nvim_get_current_buf()
  if not have_corfli() then
    return false
  end
  local lines = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
  local tmp = vim.fn.tempname() .. ".cfl"
  vim.fn.writefile(lines, tmp)
  local r = vim.system({ cmd(), "fmt", tmp }, { text = true }):wait(5000)
  local ok = r.code == 0
  if ok then
    local out = vim.fn.readfile(tmp)
    if not vim.deep_equal(out, lines) then
      local views = {}
      for _, w in ipairs(vim.fn.win_findbuf(buf)) do
        views[w] = vim.api.nvim_win_call(w, vim.fn.winsaveview)
      end
      vim.api.nvim_buf_set_lines(buf, 0, -1, false, out)
      for w, v in pairs(views) do
        vim.api.nvim_win_call(w, function()
          vim.fn.winrestview(v)
        end)
      end
    end
  elseif not quiet then
    notify("not formatted: the code has errors (see :CorfliCheck)", vim.log.levels.WARN)
  end
  os.remove(tmp)
  return ok
end

-- ---------- errors ----------

--- corfli's error messages, as {file, lnum, col, width, msg}:
---   error: the message
---    --> file.cfl:3:7
---     |  ...  ^^^ label
---      = a note
function M.parse(text)
  local out, cur = {}, nil
  for line in (text .. "\n"):gmatch("(.-)\r?\n") do
    local msg = line:match("^error: (.*)$")
    if msg then
      cur = { msg = msg, width = 1 }
      if not msg:match("^couldn't compile") then
        table.insert(out, cur)
      end
    elseif cur then
      local f, l, c = line:match("^%s*%-%->%s+(.+):(%d+):(%d+)%s*$")
      if f then
        cur.file, cur.lnum, cur.col = f, tonumber(l), tonumber(c)
      else
        local carets, label = line:match("^%s*|%s*(%^+)%s*(.*)$")
        if carets then
          cur.width = #carets
          if label ~= "" then
            cur.msg = cur.msg .. " (" .. label .. ")"
          end
        else
          local note = line:match("^%s+= (.*)$")
          if note then
            cur.msg = cur.msg .. "\n" .. note
          end
        end
      end
    end
  end
  return out
end

local function bufs_in(root)
  local out = {}
  for _, b in ipairs(vim.api.nvim_list_bufs()) do
    if vim.api.nvim_buf_is_loaded(b) and vim.bo[b].filetype == "corfli" then
      local name = vim.api.nvim_buf_get_name(b)
      if name ~= "" and (vim.fs.dirname(name) == root or vim.startswith(name, root .. "/")) then
        out[vim.fs.normalize(vim.fn.resolve(name))] = b
      end
    end
  end
  return out
end

--- Puts the errors where they are. A project's check covers all of its
--- open files; a lone file's covers that file (`only`), so other files'
--- errors stay. With `qf`, the errors go in the quickfix list too.
local function show(root, errs, qf, only)
  local bufs = bufs_in(root)
  local per = {}
  local items = {}
  for _, e in ipairs(errs) do
    if e.file then
      local path = e.file:sub(1, 1) == "/" and e.file or (root .. "/" .. e.file)
      path = vim.fs.normalize(vim.fn.resolve(path))
      table.insert(items, { filename = path, lnum = e.lnum, col = e.col, text = e.msg:gsub("\n", " | "), type = "E" })
      local b = bufs[path]
      if b then
        local text = vim.api.nvim_buf_get_lines(b, e.lnum - 1, e.lnum, false)[1] or ""
        local col = vim.fn.byteidx(text, e.col - 1)
        if col < 0 then
          col = #text
        end
        local end_col = vim.fn.byteidx(text, e.col - 1 + e.width)
        if end_col < 0 then
          end_col = #text
        end
        per[b] = per[b] or {}
        table.insert(per[b], {
          lnum = e.lnum - 1,
          col = col,
          end_col = math.max(end_col, col + 1),
          severity = vim.diagnostic.severity.ERROR,
          source = "corfli",
          message = e.msg,
        })
      end
    else
      table.insert(items, { text = e.msg:gsub("\n", " | "), type = "E" })
    end
  end
  for _, b in pairs(bufs) do
    if not only or b == only or per[b] then
      vim.diagnostic.set(ns, b, per[b] or {})
    end
  end
  if qf then
    vim.fn.setqflist({}, "r", { title = "corfli check", items = items })
  end
end

-- the newest check of each project or file; an older one's answer that
-- comes later is dropped
local checks = {}

--- Checks the project (or the file), without building it.
function M.check(buf, opts)
  opts = opts or {}
  buf = (buf == nil or buf == 0) and vim.api.nvim_get_current_buf() or buf
  if not have_corfli() then
    return
  end
  local cwd, args = target(buf)
  local key = cwd .. "/" .. (args[1] or "")
  checks[key] = (checks[key] or 0) + 1
  local mine = checks[key]
  vim.system(vim.list_extend({ cmd(), "check" }, args), { cwd = cwd, text = true }, function(r)
    vim.schedule(function()
      if checks[key] ~= mine then
        return
      end
      local errs = M.parse(r.stderr or "")
      show(cwd, errs, opts.qf, #args > 0 and buf or nil)
      if opts.report then
        if #errs == 0 then
          notify("no errors")
        else
          notify(#errs .. (#errs == 1 and " error" or " errors") .. " (in the quickfix list)", vim.log.levels.WARN)
        end
      end
    end)
  end)
end

-- ---------- running ----------

--- `corfli <sub> ...` in a terminal at the bottom, for the project or the
--- file (run and test there, so key() and input() work).
function M.terminal(sub, extra)
  if not have_corfli() then
    return
  end
  vim.cmd("silent! update")
  local cwd, args = target(0)
  local argv = vim.list_extend({ cmd(), sub }, args)
  if extra and #extra > 0 then
    if sub == "run" then
      table.insert(argv, "--")
    end
    vim.list_extend(argv, extra)
  end
  vim.cmd("botright 15new")
  vim.fn.jobstart(argv, { cwd = cwd, term = true })
  vim.bo.bufhidden = "wipe"
  vim.cmd("startinsert")
end

--- `corfli build` (or any other command) in the background; the errors
--- go where they are and into the quickfix list.
function M.background(sub, extra)
  if not have_corfli() then
    return
  end
  vim.cmd("silent! update")
  local buf = vim.api.nvim_get_current_buf()
  local cwd, args = target(buf)
  local argv = vim.list_extend({ cmd(), sub }, args)
  vim.list_extend(argv, extra or {})
  vim.system(argv, { cwd = cwd, text = true }, function(r)
    vim.schedule(function()
      local out = (r.stderr or "") .. (r.stdout or "")
      if sub == "build" or sub == "check" then
        local errs = M.parse(r.stderr or "")
        show(cwd, errs, true, #args > 0 and buf or nil)
      end
      local last = vim.trim(out):match("[^\n]*$") or ""
      if r.code == 0 then
        notify(vim.trim(out) ~= "" and vim.trim(out) or ("corfli " .. sub .. ": done"))
      else
        notify(vim.trim(out) ~= "" and vim.trim(out) or last, vim.log.levels.WARN)
      end
      if sub == "fix" then
        vim.cmd("checktime")
      end
    end)
  end)
end

-- ---------- setting up a buffer ----------

local commands_made = false

local function make_commands()
  if commands_made then
    return
  end
  commands_made = true
  local c = vim.api.nvim_create_user_command
  c("CorfliRun", function(o)
    M.terminal("run", o.fargs)
  end, { nargs = "*", desc = "corfli run (arguments go to the program)" })
  c("CorfliTest", function(o)
    M.terminal("test", o.fargs)
  end, { nargs = "*", desc = "corfli test" })
  c("CorfliBuild", function(o)
    M.background("build", o.fargs)
  end, { nargs = "*", desc = "corfli build (-d debug, -w Windows)" })
  c("CorfliCheck", function()
    M.check(0, { qf = true, report = true })
  end, { desc = "corfli check: errors where they are and in the quickfix list" })
  c("CorfliFmt", function()
    M.format(0)
  end, { desc = "corfli fmt on this buffer" })
  c("CorfliFix", function()
    M.background("fix")
  end, { desc = "corfli fix: repair corfli.toml" })
end

function M.attach(buf)
  make_commands()
  local group = vim.api.nvim_create_augroup("corfli_buf_" .. buf, { clear = true })
  vim.api.nvim_create_autocmd("BufWritePre", {
    group = group,
    buffer = buf,
    callback = function()
      if opt("format_on_save", true) and vim.fn.executable(cmd()) == 1 then
        M.format(buf, true)
      end
    end,
  })
  vim.api.nvim_create_autocmd("BufWritePost", {
    group = group,
    buffer = buf,
    callback = function()
      if opt("check_on_save", true) and vim.fn.executable(cmd()) == 1 then
        M.check(buf)
      end
    end,
  })
  if opt("check_on_save", true) and vim.fn.executable(cmd()) == 1 and vim.api.nvim_buf_get_name(buf) ~= "" then
    M.check(buf)
  end
  if not opt("no_mappings", false) then
    local map = function(lhs, rhs, desc)
      vim.keymap.set("n", "<localleader>" .. lhs, rhs, { buffer = buf, desc = desc })
    end
    map("r", "<cmd>CorfliRun<cr>", "corfli run")
    map("t", "<cmd>CorfliTest<cr>", "corfli test")
    map("b", "<cmd>CorfliBuild<cr>", "corfli build")
    map("c", "<cmd>CorfliCheck<cr>", "corfli check")
    map("f", "<cmd>CorfliFmt<cr>", "corfli fmt")
  end
end

vim.diagnostic.config({ virtual_text = true, severity_sort = true }, ns)

return M
