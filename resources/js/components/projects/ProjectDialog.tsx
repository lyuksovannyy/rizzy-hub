import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import { useLast } from '@/lib/last';

export interface EditedProject {
    uuid: string;
    name: string;
    tags: string[];
}

/** Creates a project, or edits the name and tags of the one given. */
export default function ProjectDialog({
    project,
    onClose,
}: {
    project: EditedProject | 'new' | null;
    onClose: () => void;
}) {
    const shown = useLast(project);
    const existing = shown === 'new' ? null : shown;

    return (
        <Dialog open={project !== null} onClose={onClose} title={existing ? 'Edit project' : 'Create project'}>
            <Form
                key={existing?.uuid ?? 'new'}
                action={existing ? `/projects/${existing.uuid}` : '/projects'}
                method={existing ? 'put' : 'post'}
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-3"
            >
                {({ errors, processing }) => (
                    <>
                        <Field
                            label="Name"
                            name="name"
                            defaultValue={existing?.name}
                            placeholder="Home lab"
                            maxLength={100}
                            error={errors.name}
                        />
                        <Field
                            label="Tags, comma separated (optional)"
                            name="tags"
                            defaultValue={existing?.tags.join(', ')}
                            placeholder="infra, storage"
                            maxLength={300}
                            error={errors.tags}
                        />
                        <p className="text-xs text-fg-muted">Up to 8. The first one is the group a project is in.</p>
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>
                                {existing
                                    ? processing
                                        ? 'Saving…'
                                        : 'Save project'
                                    : processing
                                      ? 'Creating…'
                                      : 'Create project'}
                            </Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
