# The admin of a setup that was completed here, for a hub that has no record of it.
if not is_completed():
    answer({"completed": False, "admin": None})
else:
    admin = made_by_hub(ARGS["nonce"]).first()
    proven = admin is not None and admin.is_active and admin.is_superuser
    answer({"completed": True, "admin": {"uuid": str(admin.uuid), "username": admin.username} if proven else None})
