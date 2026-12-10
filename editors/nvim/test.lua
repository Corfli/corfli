-- Headless checks for the plugin:
--   CORFLI=path/to/corfli FILES="a.cfl\nb.cfl" nvim --headless --clean \
--     --cmd "set rtp^=editors/nvim" -c "luafile editors/nvim/test.lua"
-- Every file has to come back the same after its indentation is taken away
-- and = puts it back (the files are laid out by corfli fmt already).

vim.g.corfli_format_on_save = false
vim.g.corfli_check_on_save = false
vim.g.corfli_cmd = os.getenv("CORFLI") or "corfli"
local corfli = require("corfli")
local failed = 0
local function fail(msg)
  failed = failed + 1
  print("FAIL " .. msg)
end

-- 1. indenting
local files = vim.split(os.getenv("FILES") or "", "\n", { trimempty = true })
for _, f in ipairs(files) do
  vim.cmd("edit! " .. vim.fn.fnameescape(f))
  if vim.bo.filetype ~= "corfli" then
    fail(f .. ": filetype is " .. vim.bo.filetype)
  end
  vim.cmd("syntax sync fromstart")
  local orig = vim.api.nvim_buf_get_lines(0, 0, -1, false)
  local flat = {}
  for i, l in ipairs(orig) do
    local c = l:find("%S")
    local inside = c and not l:match("^%s*/%*") and vim.fn.synIDattr(vim.fn.synID(i, c, 1), "name") == "corfliBlockComment"
    flat[i] = inside and l or l:gsub("^%s+", "")
  end
  vim.api.nvim_buf_set_lines(0, 0, -1, false, flat)
  vim.cmd("syntax sync fromstart")
  vim.cmd("silent normal! gg=G")
  local got = vim.api.nvim_buf_get_lines(0, 0, -1, false)
  local shown = 0
  for i = 1, #orig do
    if got[i] ~= orig[i] then
      if shown == 0 then
        fail(f)
      end
      if shown < 4 then
        print(("  line %d: want [%s]\n          got  [%s]"):format(i, orig[i], got[i] or ""))
      end
      shown = shown + 1
    end
  end
  vim.cmd("bwipe!")
end
print(("indent: %d files"):format(#files))

-- 2. formatting a buffer with corfli fmt
local tmp = vim.fn.tempname() .. ".cfl"
vim.fn.writefile({ "fn f(int n) -> int {", "return n * 2   ", "}", "", "", "print(f(2))" }, tmp)
vim.cmd("edit! " .. tmp)
corfli.format(0, true)
local want = { "fn f(int n) -> int {", "    return n * 2", "}", "", "print(f(2))" }
if not vim.deep_equal(vim.api.nvim_buf_get_lines(0, 0, -1, false), want) then
  fail("format: " .. vim.inspect(vim.api.nvim_buf_get_lines(0, 0, -1, false)))
end
vim.cmd("bwipe!")

-- 3. errors from corfli check, at their place
local bad = vim.fn.tempname() .. ".cfl"
vim.fn.writefile({ "x := 5", "y := x + \"hi\"", "print(y)" }, bad)
vim.cmd("edit! " .. bad)
local buf = vim.api.nvim_get_current_buf()
corfli.check(buf)
vim.wait(10000, function()
  return #vim.diagnostic.get(buf) > 0
end, 50)
local d = vim.diagnostic.get(buf)
if #d == 0 then
  fail("check: no error shown")
else
  print(("check: line %d col %d-%d: %s"):format(d[1].lnum + 1, d[1].col, d[1].end_col, d[1].message))
  if d[1].lnum ~= 1 then
    fail("check: wrong line")
  end
end
vim.cmd("bwipe!")

-- 3b. two lone files in one folder, checked at once: one's (empty)
-- answer doesn't take away the other's errors
local dir = vim.fn.tempname()
vim.fn.mkdir(dir, "p")
vim.fn.writefile({ "print(1)" }, dir .. "/good.cfl")
vim.fn.writefile({ "print(1 + true)" }, dir .. "/bad.cfl")
vim.cmd("edit! " .. dir .. "/bad.cfl")
local b_bad = vim.api.nvim_get_current_buf()
vim.cmd("edit! " .. dir .. "/good.cfl")
local b_good = vim.api.nvim_get_current_buf()
corfli.check(b_bad)
corfli.check(b_good)
vim.wait(3000, function()
  return false
end, 50)
if #vim.diagnostic.get(b_bad) ~= 1 or #vim.diagnostic.get(b_good) ~= 0 then
  fail(("two files: bad has %d errors, good %d"):format(#vim.diagnostic.get(b_bad), #vim.diagnostic.get(b_good)))
end
vim.cmd("bwipe! " .. b_bad .. " " .. b_good)

-- 4. colors
local snip = vim.fn.tempname() .. ".cfl"
vim.fn.writefile({
  'fn greet(string name) -> string {',
  '    return "hi {name:<8}!" // say hi',
  '}',
  'n := 0x1F + 2.5',
  "c := 'a'",
}, snip)
vim.cmd("edit! " .. snip)
vim.cmd("syntax sync fromstart")
local function at(l, c)
  return vim.fn.synIDattr(vim.fn.synID(l, c, 1), "name")
end
local expect = {
  { 1, 1, "corfliKeyword" },
  { 1, 4, "corfliFuncDef" },
  { 1, 10, "corfliType" },
  { 2, 5, "corfliKeyword" },
  { 2, 12, "corfliString" },
  { 2, 16, "corfliInterpDelim" },
  { 2, 21, "corfliFormat" },
  { 2, 30, "corfliComment" },
  { 4, 6, "corfliNumber" },
  { 4, 13, "corfliFloat" },
  { 5, 6, "corfliChar" },
}
for _, e in ipairs(expect) do
  local got = at(e[1], e[2])
  if got ~= e[3] then
    fail(("color at %d:%d is %s, not %s"):format(e[1], e[2], got, e[3]))
  end
end
vim.cmd("bwipe!")

-- 5. commands
for _, c in ipairs({ "CorfliRun", "CorfliTest", "CorfliBuild", "CorfliCheck", "CorfliFmt", "CorfliFix" }) do
  if vim.fn.exists(":" .. c) ~= 2 then
    fail("no :" .. c)
  end
end

print(failed == 0 and "all good" or (failed .. " failed"))
vim.cmd(failed == 0 and "qa!" or "cq!")
