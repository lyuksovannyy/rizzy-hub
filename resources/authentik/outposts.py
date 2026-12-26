from uuid import UUID

from django.db import transaction

from authentik.outposts.models import Outpost, OutpostType
from authentik.providers.proxy.models import ProxyProvider


def keep(outpost, guards):
    """Gives an outpost these guards of the hub and Authentik's own URL to send people to. What
    the hub didn't make stays, and nothing is saved, and so reloaded, without a change."""
    has = set(outpost.providers.filter(name__in=ARGS["guards"]).values_list("name", flat=True))
    missing = ProxyProvider.objects.filter(name__in=set(guards) - has)
    surplus = ProxyProvider.objects.filter(name__in=has - set(guards))
    config = outpost.config
    if not missing and not surplus and config.authentik_host == ARGS["url"]:
        return
    outpost.providers.add(*missing)
    outpost.providers.remove(*surplus)
    config.authentik_host = ARGS["url"]
    outpost.config = config
    outpost.save()


with transaction.atomic():
    # The same as in apply.py: whoever holds an outpost's token reads what guards the apps.
    admin = User.objects.select_for_update(of=("self",)).filter(uuid=ARGS["admin"]).first()
    if admin is None or not admin.is_active or not admin.is_superuser:
        refuse("The admin made during its setup is no longer its admin, so nothing was put into it.")

    keep(Outpost.objects.get(managed="goauthentik.io/outposts/embedded"), ARGS["embedded"])
    for wanted in ARGS["outposts"]:
        outpost, _ = Outpost.objects.get_or_create(
            uuid=UUID(wanted["uuid"]), defaults={"name": wanted["name"], "type": OutpostType.PROXY}
        )
        keep(outpost, wanted["guards"])

token = None
if ARGS["token_of"]:
    token = Outpost.objects.get(uuid=ARGS["token_of"]).token.key
answer(token)
