-- Indenting the way `corfli fmt` lays code out: a level for each { ( [,
-- `case` and `default` one level inside a switch and their code one more,
-- a closing bracket back at its opening line's level, and a line that
-- goes on from the one above (`a +` then `b`) one level further in.

local M = {}

local fn = vim.fn

-- a bracket inside a string, char or comment doesn't count
local function skip()
  local name = fn.synIDattr(fn.synID(fn.line("."), fn.col("."), 1), "name")
  return name:find("String") ~= nil or name:find("Comment") ~= nil or name:find("Char") ~= nil
end

local pairs_ = { ["{"] = "}", ["("] = ")", ["["] = "]" }
local escaped = { ["{"] = "{", ["("] = "(", ["["] = "\\[", ["}"] = "}", [")"] = ")", ["]"] = "\\]" }
local closers = { ["}"] = "{", [")"] = "(", ["]"] = "[" }

-- the innermost bracket still open at the start of line `lnum`:
-- (its line, its character), or nil
local function enclosing(lnum)
  local best
  for open, close in pairs(pairs_) do
    fn.cursor(lnum, 1)
    local l, c = unpack(fn.searchpairpos(escaped[open], "", escaped[close], "bWn", skip))
    if l > 0 and (not best or l > best[1] or (l == best[1] and c > best[2])) then
      best = { l, c, open }
    end
  end
  return best
end

-- the last character of a line that's code (not in a comment), or ""
local function last_code_char(lnum)
  local text = fn.getline(lnum)
  for c = #text, 1, -1 do
    local ch = text:sub(c, c)
    if not ch:match("%s") then
      local name = fn.synIDattr(fn.synID(lnum, c, 1), "name")
      if not name:find("Comment") then
        return ch, text:sub(1, c)
      end
    end
  end
  return "", ""
end

-- the closest line above that has code on it (blank and comment-only
-- lines are skipped)
local function prev_code(lnum)
  local l = fn.prevnonblank(lnum - 1)
  while l > 0 do
    if last_code_char(l) ~= "" then
      return l
    end
    l = fn.prevnonblank(l - 1)
  end
  return 0
end

-- does a statement go on after this line? (it ends in an operator)
local function goes_on(lnum)
  local ch, code = last_code_char(lnum)
  if ch == "" then
    return false
  end
  if code:match("%+%+$") or code:match("%-%-$") then
    return false
  end
  if code:match("%f[%w_]and$") or code:match("%f[%w_]or$") or code:match("%f[%w_]not$") then
    return true
  end
  return ch:match("[%+%-%*/%%=<>&|!%^~%.]") ~= nil
end

-- the indent of the statement the bracket at (l, c) is part of: a line
-- that closes an earlier bracket before it belongs to that bracket's
-- statement (`int b) {` after `fn f(int a,`), and a line that goes on from
-- the one above belongs to the line it started on (`if a &&` then `b {`)
local function open_base(l, c, depth)
  depth = depth or 0
  local e = enclosing(l)
  if e and depth < 20 then
    fn.cursor(e[1], e[2])
    local cl, cc = unpack(fn.searchpairpos(escaped[e[3]], "", escaped[pairs_[e[3]]], "nW", skip))
    if cl == l and cc < c then
      return open_base(e[1], e[2], depth + 1)
    end
  end
  if not e or e[3] == "{" then
    local p = prev_code(l)
    while p > 0 and (not e or p > e[1]) and goes_on(p) do
      l = p
      p = prev_code(l)
    end
  end
  return fn.indent(l)
end

function M.get(lnum)
  lnum = lnum or vim.v.lnum
  local view = fn.winsaveview()
  local ok, ind = pcall(function()
    local sw = fn.shiftwidth()
    local text = fn.getline(lnum)
    local first = text:match("^%s*(%S)")
    -- inside a /* comment */ that started above: as it's written
    local col0 = text:find("%S")
    if col0 and not text:match("^%s*/%*") and fn.synIDattr(fn.synID(lnum, col0, 1), "name") == "corfliBlockComment" then
      return -1
    end
    -- a closing bracket: where its opening line is
    if first and closers[first] then
      local col = text:find("%S")
      fn.cursor(lnum, col)
      local open = closers[first]
      local l, c = unpack(fn.searchpairpos(escaped[open], "", escaped[first], "bWn", skip))
      if l > 0 then
        return open_base(l, c)
      end
      return 0
    end
    local enc = enclosing(lnum)
    local ind = 0
    local in_braces = true
    if enc then
      local open_line = fn.getline(enc[1])
      ind = open_base(enc[1], enc[2]) + sw
      in_braces = enc[3] == "{"
      if in_braces and open_line:match("^%s*switch%f[^%w_]") then
        local label = text:match("^%s*case%f[^%w_]") or text:match("^%s*default%f[^%w_]")
        if not label and text:match("^%s*//") then
          -- a comment above a case lines up with it
          local nxt = fn.nextnonblank(lnum + 1)
          local nt = nxt > 0 and fn.getline(nxt) or ""
          label = nt:match("^%s*case%f[^%w_]") or nt:match("^%s*default%f[^%w_]")
        end
        if not label then
          ind = ind + sw
        end
      end
    end
    if in_braces and first and not text:match("^%s*//") then
      local p = prev_code(lnum)
      if p > 0 and (not enc or p > enc[1]) and goes_on(p) then
        ind = ind + sw
      end
    end
    return ind
  end)
  fn.winrestview(view)
  if not ok then
    return -1
  end
  return ind
end

return M
