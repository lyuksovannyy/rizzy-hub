from django.db import transaction

with transaction.atomic():
    # Whatever is put in here lets people into apps, so the admin the hub proved has to be there
    # at this very moment: a retry may meet another database than the check before it did.
    if ARGS["admin"]:
        admin = User.objects.select_for_update(of=("self",)).filter(uuid=ARGS["admin"]).first()
        if admin is None or not admin.is_active or not admin.is_superuser:
            refuse("The admin made during its setup is no longer its admin, so nothing was put into it.")

    apply(ARGS["blueprint"])

    if ARGS["outpost"]:
        # A guard: the embedded outpost answers for it, and sends people to Authentik's own URL.
        from authentik.outposts.models import Outpost
        from authentik.providers.proxy.models import ProxyProvider

        outpost = Outpost.objects.get(managed="goauthentik.io/outposts/embedded")
        outpost.providers.add(ProxyProvider.objects.get(name=ARGS["outpost"]["provider"]))
        config = outpost.config
        config.authentik_host = ARGS["outpost"]["url"]
        outpost.config = config
        outpost.save()
