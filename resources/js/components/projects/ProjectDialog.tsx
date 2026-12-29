import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import LookFields, { sameLook } from '@/components/ui/LookFields';
import TagField from '@/components/ui/TagField';
import { useLast, useOpenings } from '@/lib/last';
import type { KnownTag } from '@/types/inventories';
import type { Look } from '@/types/look';

export interface EditedProject extends Look {
    uuid: string;
    name: string;
    tags: string[];
    summary: string | null;
}

/** Creates a project, or edits the details of the one given. */
export default function ProjectDialog(props: {
    project: EditedProject | 'new' | null;
    /** Every tag in use, to pick from. */
    known: KnownTag[];
    onClose: () => void;
}) {
    return <Editor key={useOpenings(props.project !== null)} {...props} />;
}

/** The hub finds these two by name, and makes one when it is missing. */
const keptByName: Record<string, string> = {
    'Installed apps':
        'Apps from Supported services go into the project named Installed apps, T3 Code into AI. Renamed, it keeps its services, and the next install creates a new one.',
    AI: 'T3 Code goes into the project named AI. Renamed, it keeps its services, and the next install creates a new one.',
};

function Editor({
    project,
    known,
    onClose,
}: {
    project: EditedProject | 'new' | null;
    known: KnownTag[];
    onClose: () => void;
}) {
    const shown = useLast(project);
    const existing = shown === 'new' ? null : shown;
    const [before] = useState({
        tags: existing?.tags ?? [],
        look: { icon: existing?.icon ?? null, color: existing?.color ?? null },
    });
    const [tags, setTags] = useState(before.tags);
    const [look, setLook] = useState<Look>(before.look);

    return (
        <Dialog
            open={project !== null}
            onClose={onClose}
            title={existing ? 'Edit project' : 'Create project'}
            description={existing && keptByName[existing.name]}
            dirty={!sameLook(look, before.look) || tags.join() !== before.tags.join()}
        >
            <Form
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
                            label="Summary (optional)"
                            name="summary"
                            defaultValue={existing?.summary ?? ''}
                            placeholder="Photos and films for the family"
                            maxLength={200}
                            error={errors.summary}
                        />
                        <TagField
                            label="Tags (optional)"
                            name="tags"
                            value={tags}
                            onChange={setTags}
                            known={known}
                            help="Enter or a space adds one, up to 8. The first is the group a project is in."
                            error={errors.tags}
                        />
                        <LookFields look={look} onChange={setLook} fallback="projects" errors={errors} />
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
