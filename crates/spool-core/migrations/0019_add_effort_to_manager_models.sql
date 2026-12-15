-- The reasoning level each manager works at, next to its model.
-- What the user asked for, such as `high`; null while Claude Code decides.
ALTER TABLE manager_models ADD COLUMN chosen_effort text;
-- The level Claude Code last said it works at; null too for a model that has no levels.
ALTER TABLE manager_models ADD COLUMN reported_effort text;
