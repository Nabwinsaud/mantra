-- An AI agent platform: agents hold conversations, messages trigger tool calls.
-- Foreign keys are deliberately left without indexes so Mantra's health check and
-- query plan explainer have real problems to find.
CREATE TABLE agents (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL UNIQUE,
    model text NOT NULL,
    temperature numeric(3,2) NOT NULL DEFAULT 0.7,
    system_prompt text,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE conversations (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    agent_id bigint NOT NULL REFERENCES agents(id),
    title text,
    started_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE messages (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    conversation_id bigint NOT NULL REFERENCES conversations(id),
    role text NOT NULL CHECK (role IN ('system', 'user', 'assistant', 'tool')),
    content text NOT NULL,
    tokens integer NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE tool_calls (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    message_id bigint NOT NULL REFERENCES messages(id),
    tool_name text NOT NULL,
    arguments jsonb NOT NULL DEFAULT '{}',
    status text NOT NULL,
    latency_ms integer NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE prompt_templates (
    id serial PRIMARY KEY,
    agent_id bigint REFERENCES agents(id),
    name text NOT NULL,
    body text NOT NULL,
    version integer NOT NULL DEFAULT 1
);

INSERT INTO agents (name, model, temperature, system_prompt) VALUES
 ('support-triage',       'claude-haiku-5-5',  0.20, 'Classify and route support tickets.'),
 ('code-reviewer',        'claude-opus-5-5',   0.10, 'Review pull requests for bugs.'),
 ('research-assistant',   'claude-opus-5-5',   0.70, 'Answer questions with sources.'),
 ('sql-copilot',          'claude-sonnet-5-5', 0.00, 'Write and explain PostgreSQL.'),
 ('release-notes-writer', 'claude-sonnet-5-5', 0.50, 'Summarise merged changes.'),
 ('data-labeler',         'claude-haiku-5-5',  0.00, 'Label training examples.');

INSERT INTO conversations (agent_id, title, started_at)
SELECT 1 + g % 6, 'Session ' || g, now() - g * interval '7 minutes'
FROM generate_series(1, 3000) g;

INSERT INTO messages (conversation_id, role, content, tokens, created_at)
SELECT 1 + g % 3000,
       (ARRAY['user', 'assistant', 'tool', 'assistant'])[1 + g % 4],
       'message ' || g,
       20 + (g * 37) % 900,
       now() - g * interval '20 seconds'
FROM generate_series(1, 60000) g;

-- Each call's agent follows message -> conversation -> agent; some agents fail far more.
INSERT INTO tool_calls (message_id, tool_name, arguments, status, latency_ms, created_at)
SELECT message_id,
       (ARRAY['web_search', 'run_sql', 'read_file', 'send_email', 'vector_search'])[1 + g % 5],
       jsonb_build_object('query', 'request ' || g),
       CASE WHEN g % (3 + agent * agent) = 0 THEN 'error' WHEN g % 23 = 0 THEN 'timeout' ELSE 'ok' END,
       60 + (g * 53) % 900 + agent * 210,
       now() - g * interval '3 seconds'
FROM (
    SELECT g, 1 + g % 60000 AS message_id, 1 + (1 + (1 + g % 60000) % 3000) % 6 AS agent
    FROM generate_series(1, 200000) g
) calls;

INSERT INTO prompt_templates (agent_id, name, body) VALUES
 (1, 'triage', 'Route this ticket: {{ticket}}'),
 (4, 'explain', 'Explain this plan: {{plan}}');

ANALYZE;
