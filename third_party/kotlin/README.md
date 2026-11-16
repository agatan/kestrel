# Kotlin test data

Unmodified copies of test data (and of the `LanguageFeature` sources the body conformance suite
reads) from the Kotlin Programming Language repository
(https://github.com/JetBrains/kotlin), at the commit in `COMMIT` (tag `v2.4.21`), for the directories in `PATHS`.
Each directory keeps its upstream relative path, so this directory works as `KOTLIN_REPO` for the
conformance tests (they default to it).

Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors. Licensed under
the Apache License, Version 2.0 (`LICENSE.txt`, a copy of upstream `license/LICENSE.txt`); the
upstream NOTICE is `NOTICE.txt`. None of the mirrored directories is listed as third-party code in
upstream `license/README.md`.

To update, run `scripts/sync_kotlin_testdata.sh [<commit>]` (a commit argument re-pins `COMMIT`)
and commit the result. Do not edit files here by hand.
