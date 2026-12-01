This request asks to find every place where something holds. Do not search yourself: the harness searches the whole project and shows you the candidates in parts. Say how to search, in these lines and nothing else:
Search: literals        (string literals; for text, messages, keys, hardcoded values)
or
Search: matches <regex> (lines that match; for calls, patterns, missing guards)
Globs: <file globs to cover, comma-separated; empty for all source files>
Exclude calls: <for literals: the calls whose strings are already handled, comma-separated, e.g. t, tr!, i18n.t>
Judge: <the question to ask of each candidate, in one line>
