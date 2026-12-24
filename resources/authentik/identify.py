admin = User.objects.filter(uuid=ARGS["admin"]).first()
if admin is None:
    answer("The admin made during its setup is not in it.")
elif not admin.is_active:
    answer("The admin made during its setup is deactivated in it. Activate it there, then deploy Authentik again.")
elif not admin.is_superuser:
    answer("The admin made during its setup is no longer an admin in it. Make it one there, then deploy Authentik again.")
else:
    answer(None)
