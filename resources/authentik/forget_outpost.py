from django.db import transaction

from authentik.outposts.models import Outpost

# Its account goes with it, and so does the token.
with transaction.atomic():
    for outpost in Outpost.objects.filter(uuid=ARGS["uuid"]):
        username = outpost.user_identifier
        outpost.delete()
        User.objects.filter(username=username).delete()
