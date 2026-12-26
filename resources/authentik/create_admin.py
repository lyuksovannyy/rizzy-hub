from authentik.core.models import Group
from django.db import connection, transaction

with transaction.atomic():
    # Nobody can be added between the check and the new admin.
    with connection.cursor() as cursor:
        cursor.execute(f"LOCK TABLE {User._meta.db_table} IN SHARE ROW EXCLUSIVE MODE")
    if is_completed():
        refuse("Its setup was completed before, so the hub can't add or change an admin.")
    if people(ARGS["nonce"]).exists():
        refuse("It already has accounts the hub didn't make, so the hub can't add an admin.")

    # An attempt that was cut off may have left the admin behind; it is carried on with.
    left = made_by_hub(ARGS["nonce"]).first()
    taken = User.objects.filter(username__iexact=ARGS["username"])
    # An attempt the hub gave up may still be trying. The ids sort by when attempts began.
    if left and left.attributes.get(ATTEMPT, "") > ARGS["attempt"]:
        refuse("A later attempt has made the admin.")
    if left:
        taken = taken.exclude(pk=left.pk)
    if taken.exists():
        refuse(f"The username {ARGS['username']} is taken in Authentik.")

    group, _ = Group.objects.get_or_create(name=ARGS["group"], defaults={"is_superuser": True})
    admin = {
        "model": "authentik_core.user",
        "state": "present" if left else "must_created",
        "identifiers": {"pk": left.pk} if left else {"username": ARGS["username"]},
        "attrs": {
            "username": ARGS["username"],
            "name": ARGS["name"],
            "email": ARGS["email"],
            "password": ARGS["password"],
            "type": "internal",
            "is_active": True,
            "groups": [str(group.pk)],
            "attributes": {NONCE: ARGS["nonce"], ATTEMPT: ARGS["attempt"], MADE_BY: ARGS["made_by"]},
        },
    }
    apply(json.dumps({"version": 1, "metadata": {"name": "Rizzy Hub admin"}, "entries": [admin]}))
