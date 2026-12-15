# TODO

Implement quickfix list. The list should be displayed in special non editable buffer, like fugitive or undotree.

Take inspiration from quicker.nvim plugin!

This should be a built-in feature.

The list by itself is iterable with commands :qnext :qprev as well as ]q [q keybindings.

Fuzzy finder by default has ^q keybind which adds all entries into the quickfix list.

Each quickfix list may be exported with :qexport and imported with :qimport as well as keybindings <leader>Ql (import/load) and <leader>Qs (export/save). When exporting it should just save in format of <filepath>:<line>:<char>? (character should be optional). If quckfix contains entries located not in files (e.g values in temp buffers) there should not be option to export it.

To show hide quickfix list define <leader>q keybinding.

All keybindings should be configurable. No hardcoded values.

The quickfix list buffer should be "magic" buffer. In this buffer you can edit text in the results, and it'll apply it to the file where the entry was found (if possible, otherwise if the quickfix contains values from immutable buffers just make the whole buffer immutable).
