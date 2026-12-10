if vim.b.did_ftplugin then
  return
end
vim.b.did_ftplugin = true

local bo = vim.bo
bo.expandtab = true
bo.shiftwidth = 4
bo.softtabstop = 4
bo.tabstop = 4
bo.commentstring = "// %s"
bo.comments = "s1:/*,mb:*,ex:*/,://"
bo.formatoptions = bo.formatoptions:gsub("t", "") .. "croql"
-- `gf` on an include: `include game\player.cfl`, `include utils`
bo.suffixesadd = ".cfl"
bo.include = [[^\s*include\s\+"\=]]
bo.includeexpr = [[substitute(v:fname, '\\', '/', 'g')]]
vim.opt_local.path:prepend(vim.fn.expand("%:p:h"))

vim.b.undo_ftplugin = "setl et< sw< sts< ts< cms< com< fo< sua< inc< inex< path<"

require("corfli").attach(vim.api.nvim_get_current_buf())
