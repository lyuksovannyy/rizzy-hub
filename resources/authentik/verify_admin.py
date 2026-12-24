from django.contrib.auth.hashers import check_password

admins = list(made_by_hub(ARGS["nonce"]))
if len(admins) != 1 or admins[0].username != ARGS["username"]:
    refuse("Authentik doesn't have the admin the hub made.")
admin = admins[0]
if not admin.is_active:
    refuse("The admin the hub made is deactivated in Authentik.")
if not admin.is_superuser:
    refuse("The account the hub made is not an admin in Authentik.")
if not check_password(ARGS["password"], admin.password):
    refuse("Authentik doesn't take the password of the admin the hub made.")
answer(str(admin.uuid))
