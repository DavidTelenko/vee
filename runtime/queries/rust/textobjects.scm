; Tree-sitter textobjects query for Rust (nvim-treesitter-textobjects style)
(function_item) @function.outer
(function_item body: (block) @function.inner)

(struct_item) @class.outer
(struct_item body: (field_declaration_list) @class.inner)
(enum_item) @class.outer
(enum_item body: (enum_variant_list) @class.inner)
(impl_item) @class.outer
(impl_item body: (declaration_list) @class.inner)
(trait_item) @class.outer
(trait_item body: (declaration_list) @class.inner)

(parameter) @parameter.outer
(parameter pattern: (_) @parameter.inner)
