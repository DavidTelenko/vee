; Tree-sitter textobjects query for JavaScript/TypeScript
(function_declaration) @function.outer
(function_declaration body: (statement_block) @function.inner)
(arrow_function) @function.outer
(arrow_function body: (statement_block) @function.inner)
(method_definition) @function.outer
(method_definition body: (statement_block) @function.inner)

(class_declaration) @class.outer
(class_declaration body: (class_body) @class.inner)
