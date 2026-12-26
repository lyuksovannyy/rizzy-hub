# The admin of a setup that was completed here, for a hub that has no record of it.
if not is_completed():
    answer({"completed": False, "admin": None})
else:
    admin = made_by_hub(ARGS["nonce"]).first()
    proven = admin is not None and admin.is_active and admin.is_superuser
    found = None
    if proven:
        found = {"uuid": str(admin.uuid), "username": admin.username, "made_by": admin.attributes.get(MADE_BY)}
    answer({"completed": True, "admin": found})
