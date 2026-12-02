Plan the investigation as a JSON list of independent questions and existing files to read:
[{"goal":"question this branch will answer", "files":["path/to/file"], "depends_on":[]}]
Use at most four branches. Choose semantic responsibilities using the supplied context and graph. Shared source can be read by several branches. Do not assert conclusions before investigating. depends_on contains zero-based indices only when another branch's result is required. For a small task, propose one unit. Read only; do not propose edits. Answer with the list and nothing else.
