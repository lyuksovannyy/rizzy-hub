from authentik.core.models import AuthenticatedSession, Token
from authentik.stages.password.models import PasswordDevice
from django.db import connection, transaction

with transaction.atomic():
    # Setups that overlap end one after the other: create_admin.py takes this lock as well.
    with connection.cursor() as cursor:
        cursor.execute(f"LOCK TABLE {User._meta.db_table} IN SHARE ROW EXCLUSIVE MODE")
    admin = User.objects.filter(uuid=ARGS["admin"]).first()
    if admin is None or not admin.is_active or not admin.is_superuser:
        refuse("The admin the hub made is gone, so akadmin stays.")
    # In several places, so removing one of them doesn't make the setup look new.
    admin.attributes[COMPLETED] = True
    admin.save()
    for brand in Brand.objects.filter(default=True):
        brand.attributes[COMPLETED] = True
        brand.save()
    # Deactivated, not deleted: Authentik would make it again, with the password it was started
    # with.
    akadmin = User.objects.filter(username="akadmin").first()
    if akadmin is not None:
        PasswordDevice.set_unusable_password(akadmin)
        akadmin.is_active = False
        akadmin.attributes[COMPLETED] = True
        akadmin.save()
        AuthenticatedSession.objects.filter(user=akadmin).delete()
        # The API token of installs from before the hub stopped asking for one.
        Token.objects.filter(identifier="authentik-bootstrap-token").delete()

akadmin = User.objects.filter(username="akadmin").first()
if akadmin is not None and (akadmin.is_active or akadmin.has_usable_password()):
    refuse("akadmin could not be deactivated.")
