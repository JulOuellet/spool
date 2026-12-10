-- Images the user attached to a chat message. They go with their message, and so with
-- its conversation.
CREATE TABLE chat_images (
    id integer PRIMARY KEY,
    message_id integer NOT NULL REFERENCES chat_messages (id) ON DELETE CASCADE,
    media_type text NOT NULL CHECK (media_type IN ('png', 'jpeg', 'gif', 'webp')),
    data blob NOT NULL)
STRICT;

CREATE INDEX chat_images_message_id ON chat_images (message_id);
