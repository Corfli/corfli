if vim.b.did_indent then
  return
end
vim.b.did_indent = true

vim.bo.indentexpr = "v:lua.require'corfli.indent'.get()"
vim.bo.indentkeys = "0{,0},0),0],!^F,o,O,e,=case,=default"
vim.bo.autoindent = true
vim.bo.smartindent = false
vim.bo.cindent = false

vim.b.undo_indent = "setl inde< indk< ai< si< cin<"
