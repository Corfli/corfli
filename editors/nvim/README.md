# Corfli for Neovim

Colors, indenting, formatting and errors for `.cfl` files, and commands to
build, run and test. Needs Neovim 0.11 or later and `corfli` on the PATH.

## Installing

```sh
sh editors/nvim/install.sh
```

That copies the plugin to
`~/.local/share/nvim/site/pack/corfli/start/corfli.nvim`, where Neovim
loads it by itself. With lazy.nvim, add this instead:

```lua
{ dir = "/path/to/corfli/editors/nvim" }
```

Then `:help corfli`.
