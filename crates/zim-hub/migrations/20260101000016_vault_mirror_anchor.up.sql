-- The head the gateway last validated through a grant (blake3 hex of the
-- manifest): the trust anchor its next resolution starts from. NULL
-- until the grant is first used, and again after a re-publish.
ALTER TABLE vault_mirrors ADD COLUMN anchor TEXT;
