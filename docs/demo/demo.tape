# Record with: vhs docs/demo/demo.tape   (see docs/demo/README.md)
Output docs/demo.gif

Set Shell "bash"
Set FontSize 15
Set Width 1400
Set Height 800
Set Padding 16
Set Theme "Catppuccin Mocha"
Set TypingSpeed 55ms
Set Framerate 24

# A fresh HOME shows the first-run experience and keeps the recording out of real settings.
Hide
Type "export PS1='$ ' PATH=$PWD/target/release:$PATH HOME=$(mktemp -d) MANTRA_NO_BROWSER=1 && cd ${MANTRA_DEMO_WS:-/tmp} && clear"
Enter
Show

Type "mantra postgres://postgres:demo@localhost:5499/shop"
Sleep 400ms
Enter
Sleep 2s

# First run: pick standard editing
Sleep 1.2s
Enter
Sleep 1s

# Explorer: open public.customers and preview its rows
Ctrl+H
Sleep 400ms
Down 7
Sleep 300ms
Enter
Sleep 400ms
Down
Enter
Sleep 400ms
Down 2
Sleep 500ms
Enter
Sleep 2s

# Results: sort by country, then filter
Right 3
Sleep 300ms
Type "s"
Sleep 1.2s
Type "/usa"
Sleep 1s
Enter
Sleep 1.5s
Escape
Sleep 500ms

# A new query with schema-aware completion
Ctrl+N
Sleep 500ms
Type "SELECT c.name, o.status, o.placed_at"
Enter
Type "FROM orders o"
Enter
Type "JOIN customers c ON c.id = o.cus"
Sleep 700ms
Tab
Sleep 400ms
Type " ORDER BY o.placed_at DESC;"
Sleep 600ms

# Run it from the command palette
Ctrl+P
Sleep 900ms
Type "run st"
Sleep 900ms
Enter
Sleep 2.5s

# The palette finds every action, such as the schema diagram
Ctrl+P
Sleep 600ms
Type "diagram"
Sleep 1.2s
Escape
Sleep 800ms
Ctrl+C
Ctrl+C
Sleep 300ms
