" Corfli syntax: keywords, types, strings with {interpolation} and
" formats, raw strings, chars, numbers, // and nested /* */ comments.

if exists("b:current_syntax")
  finish
endif

syn keyword corfliKeyword fn glob priv const struct enum async await return break continue fallthrough mut
syn keyword corfliInclude include nextgroup=corfliIncludePath skipwhite
syn match corfliIncludePath "\S\+" contained
syn keyword corfliConditional if else switch case default
syn keyword corfliRepeat while for in to
syn keyword corfliWordOp and or not
syn keyword corfliBoolean true false
syn keyword corfliSelf self
syn keyword corfliType int byte bool char string double float address unsigned
syn match corfliType "\<int\.\%(short\|long\)\>"
syn keyword corfliBuiltin print input exit wait clock assert key random seed clear cursor color hide_cursor show_cursor
syn keyword corfliBuiltin read_file write_file append_file file_exists delete_file
syn keyword corfliBuiltin sqrt abs floor ceil round min max sin cos tan atan atan2 exp log log2 log10 pow
syn keyword corfliBuiltin args term timer
" `input.secret`, `x.destroy()`, `x.address`
syn match corfliBuiltin "\<input\.secret\>"
syn match corfliMember "\.\@<=\%(destroy\|address\|len\)\>"

" names: a function being made or called, and types (StructName, EnumName)
" (the last of matches that start at the same place wins, so definitions
" come after calls and types)
syn match corfliCall "\<\h\w*\ze\s*("
syn match corfliUserType "\<\u\w*\>"
syn match corfliFuncDef "\%(\<fn\s\+\)\@<=\h\w*\%(\.\h\w*\)\="
syn match corfliTypeDef "\%(\<\%(struct\|enum\)\s\+\)\@<=\h\w*"

syn match corfliNumber "\<\d[0-9_]*\>"
syn match corfliNumber "\<0x[0-9A-Fa-f_]\+\>"
syn match corfliNumber "\<0b[01_]\+\>"
syn match corfliNumber "\<0o[0-7_]\+\>"
syn match corfliFloat "\<\d[0-9_]*\.\d[0-9_]*\%([eE][+-]\=\d\+\)\=\>"
syn match corfliFloat "\<\d[0-9_]*[eE][+-]\=\d\+\>"

syn match corfliOperator ":=\|->\|\.\.\|==\|!=\|<=\|>=\|&&\|||\|++\|--\|[-+*/%]=\="

" strings: escapes, {{ }}, and {expr} or {expr:format} inside
syn match corfliEscape "\\[nrt0\\\"'{}]" contained
syn match corfliEscape "\\u{\x\+}" contained
syn match corfliBraces "{{\|}}" contained
syn cluster corfliExpr contains=corfliKeyword,corfliConditional,corfliRepeat,corfliWordOp,corfliBoolean,corfliSelf,corfliType,corfliBuiltin,corfliMember,corfliCall,corfliUserType,corfliNumber,corfliFloat,corfliOperator,corfliString,corfliRawString,corfliChar
syn region corfliInterp matchgroup=corfliInterpDelim start="{\%({\)\@!" end="}" contained oneline contains=@corfliExpr,corfliFormat
syn match corfliFormat ":[<>^]\=0\=\d*\%(\.\d\+\)\=\ze}" contained
syn region corfliString start=+"+ skip=+\\\\\|\\"+ end=+"+ oneline contains=corfliEscape,corfliBraces,corfliInterp
syn region corfliRawString start=+\<r"+ end=+"+ oneline
syn match corfliChar "'\%([^'\\]\|\\.\|\\u{\x\+}\)'"

syn keyword corfliTodo TODO FIXME XXX NOTE contained
syn region corfliComment start="//" end="$" contains=corfliTodo,@Spell
syn region corfliBlockComment start="/\*" end="\*/" contains=corfliBlockComment,corfliTodo,@Spell

hi def link corfliKeyword Keyword
hi def link corfliInclude Include
hi def link corfliIncludePath String
hi def link corfliConditional Conditional
hi def link corfliRepeat Repeat
hi def link corfliWordOp Operator
hi def link corfliBoolean Boolean
hi def link corfliSelf Special
hi def link corfliType Type
hi def link corfliUserType Type
hi def link corfliTypeDef Type
hi def link corfliBuiltin Function
hi def link corfliMember Special
hi def link corfliFuncDef Function
hi def link corfliCall Function
hi def link corfliNumber Number
hi def link corfliFloat Float
hi def link corfliOperator Operator
hi def link corfliEscape SpecialChar
hi def link corfliBraces SpecialChar
hi def link corfliInterpDelim Special
hi def link corfliFormat SpecialChar
hi def link corfliString String
hi def link corfliRawString String
hi def link corfliChar Character
hi def link corfliTodo Todo
hi def link corfliComment Comment
hi def link corfliBlockComment Comment

let b:current_syntax = "corfli"
