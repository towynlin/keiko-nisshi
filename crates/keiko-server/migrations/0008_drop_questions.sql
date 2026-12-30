-- Sessions no longer get a question; the write page's field is always "Notes".
DROP TABLE session_prompts;
ALTER TABLE entries DROP COLUMN prompt_key;
