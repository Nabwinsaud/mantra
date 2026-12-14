# Record with: vhs docs/demo/demo.tape   (see docs/demo/README.md)
Output docs/demo.gif

Set Shell "bash"
Set FontFamily "JetBrainsMono Nerd Font"
Set FontSize 17
Set Width 1600
Set Height 900
Set Padding 18
Set Theme "TokyoNight"
Set TypingSpeed 40ms
Set Framerate 24

# A fresh HOME shows the first-run experience and keeps the recording out of real settings.
Hide
Type "export PS1='$ ' PATH=$PWD/target/release:$PATH HOME=$(mktemp -d) MANTRA_NO_BROWSER=1 && cd ${MANTRA_DEMO_WS:-/tmp} && clear"
Enter
Show

Type "mantra postgres://postgres:demo@localhost:5499/agentops"
Sleep 400ms
Enter
Sleep 2s

# First run: choose vim editing
Down
Sleep 700ms
Enter
Sleep 1s

# Themes preview live as you move; Enter keeps one
Type " t"
Sleep 900ms
Down
Sleep 700ms
Down
Sleep 700ms
Down
Sleep 700ms
Down
Sleep 900ms
Up 3
Sleep 800ms
Enter
Sleep 1s

# Write a query: functions complete with a description, brackets and quotes close themselves
Type "ggdGi"
Type "SELECT a.name, count(*) AS failures, round(av"
Sleep 1.4s
Type "g(t.latency_ms)) AS avg_ms "
Enter
Type "FROM tool_calls t "
Enter
Type "JOIN messages m ON m.id = t.message_id "
Enter
Type "JOIN conversations c ON c.id = m.conversation_id "
Enter
Type "JOIN agents a ON a.id = c.agent_id "
Enter
Type "WHERE t.status = 'error' "
Enter
Type "GROUP BY a.name ORDER BY failures DESC;"
Sleep 500ms
Escape
Sleep 400ms

# Run it
Type " r"
Sleep 2.5s

# Explain it: a readable plan with findings and the index to add
Type " x"
Sleep 4s
Type "jjjjjjjjjj"
Sleep 2.5s
Escape
Sleep 600ms

# Health check: every problem in the database, worst first
Type " dh"
Sleep 3s
Type "jjjj"
Sleep 1.5s

# Destructive SQL asks first and says why; Esc keeps the data
Type "2"
Sleep 300ms
Type "ggdGi"
Type "DELETE FROM tool_calls;"
Escape
Type " r"
Sleep 3s
Escape
Sleep 800ms

Ctrl+C
Ctrl+C
Sleep 300ms
