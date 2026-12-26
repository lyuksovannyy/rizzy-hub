from authentik.core.models import Application, Group
from authentik.policies.models import PolicyBinding
from django.db import transaction

# Marks the groups the hub made, with the application each one is for.
ACCESS = "rizzy-hub-access"


def made_by_hub_for(slug):
    return Group.objects.filter(name=slug, attributes__contains={ACCESS: slug})


def only_members(slug, admin):
    """Lets only one group sign in to the application `slug`: an application without one is open to
    everybody who has an account here."""
    application = Application.objects.get(slug=slug)
    group, made = Group.objects.get_or_create(name=slug, defaults={"attributes": {ACCESS: slug}})
    if group.attributes.get(ACCESS) != slug:
        refuse(f"Authentik has a group called {slug} that the hub didn't make. Rename it there.")
    # Who is in it afterwards is up to the people who run Authentik.
    if made:
        admin.groups.add(group)
    ours = PolicyBinding.objects.filter(target=application, group=group)
    working = ours.filter(enabled=True, negate=False, dry_run=False, expiring=False).first()
    if working is None:
        ours.delete()
        PolicyBinding.objects.create(target=application, group=group, order=0)
    return group


group = None
with transaction.atomic():
    # Whatever is put in here lets people into apps, so the admin the hub proved has to be there
    # at this very moment: a retry may meet another database than the check before it did.
    if ARGS["admin"]:
        admin = User.objects.select_for_update(of=("self",)).filter(uuid=ARGS["admin"]).first()
        if admin is None or not admin.is_active or not admin.is_superuser:
            refuse("The admin made during its setup is no longer its admin, so nothing was put into it.")

    slug = ARGS["access"]
    known = slug and Application.objects.filter(slug=slug).exists()
    apply(ARGS["blueprint"])

    # In the same transaction, so nobody else gets in between.
    # One that was here without a group lets everybody in until somebody asks for the limit.
    if slug and (ARGS["limit"] or not known or made_by_hub_for(slug).exists()):
        group = only_members(slug, admin)
    if ARGS["forget"]:
        made_by_hub_for(ARGS["forget"]).delete()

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

answer(str(group.pk) if group else None)
