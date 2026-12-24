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
