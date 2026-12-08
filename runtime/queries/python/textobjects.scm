; Tree-sitter textobjects query for Python (nvim-treesitter-textobjects style)
(function_definition) @function.outer
(function_definition body: (block) @function.inner)

(class_definition) @class.outer
(class_definition body: (block) @class.inner)

(parameters (_) @parameter.inner) @parameter.outer
