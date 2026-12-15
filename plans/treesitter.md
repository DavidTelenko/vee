# Task

Implement standalone TreeSitter integration.

I want to be able to pull and build any tressitter parser without installing anything other than an editor.

I need custom fuzzy finder for tressitter languages, when I search for it and press enter it installs parser in standard OS directory, and compiles it, then in config it automatically adds it as supported.

I also want to be able to provide custom path for parsers in config to be able to piggy back off of nvim parsers, but this dependency on neovim files should be strictly user configured in config.toml and nowere in code (please review the codebase and if there's any other hardcoded dependency on neovim state refactor it).

Also please add ability to pull queries the same as we can pull parsers, by default editor should not come with prebundeled treesitter queries, when user requests language support installation via :treesitter command (which should invoke fuzzy search), the language tressitter parser as well as language queries are installed.

Host queries in github repo (currently we submodule nvim-treesitter, this is fine, just let user pull queries from there and not care about anything else).

There should not be scripts/build-parsers.sh. Instead user should be able to get notification about when the parser is parsed right after they installed it via :treesitter command. TreeSitter compiler should be bundeled with an editor and added as a submodule to repo.

grill-me
