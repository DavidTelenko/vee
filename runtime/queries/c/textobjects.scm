; Tree-sitter textobjects query for C
(function_definition) @function.outer
(function_definition body: (compound_statement) @function.inner)

(struct_specifier) @class.outer
(struct_specifier body: (field_declaration_list) @class.inner)
