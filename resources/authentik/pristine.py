from authentik.core.apps import Setup

if not Setup.get():
    raise SystemExit("Authentik's first start hasn't finished.")
answer(not is_completed() and not people(ARGS["nonce"]).exists())
