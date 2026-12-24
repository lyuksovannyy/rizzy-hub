import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';

/** Brings the hub's own machine into the WireGuard network. */
export default function AddThisMachineDialog({
    open,
    user,
    address,
    onClose,
}: {
    open: boolean;
    user: string | null;
    address: string;
    onClose: () => void;
}) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Add this machine"
            description="The hub's own machine joins the WireGuard network, so its services can get domains, and its databases and S3 answer other servers."
        >
            <Form action="/servers/local" method="post" className="space-y-3">
                {({ errors, processing }) => (
                    <>
                        <Field
                            label="Your user on this machine"
                            name="username"
                            autoComplete="off"
                            defaultValue={user ?? ''}
                            placeholder="the account that runs Podman"
                            error={errors.username}
                        />
                        <p className="text-xs text-fg-muted">
                            The hub reaches it over SSH at <code>{address}</code>. What already runs here keeps running.
                        </p>
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>
                                {processing ? 'Creating its keys…' : 'Add this machine'}
                            </Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
