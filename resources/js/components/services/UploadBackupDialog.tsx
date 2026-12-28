import { useEffect, useRef, useState } from 'react';

import ComparisonNotice from '@/components/services/ComparisonNotice';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import Icon from '@/components/ui/Icon';
import { isUnderWay, showUpload, startUpload, stopUpload, useBackupUpload } from '@/lib/backupUpload';
import type { BackupUpload } from '@/lib/backupUpload';
import { confirm } from '@/lib/confirm';
import { humanSize } from '@/lib/history';
import { reloadUnattended } from '@/lib/unlock';
import type { ProjectService } from '@/types';

/**
 * Brings a backup that was downloaded from this hub or another. Once on the page: whoever opens it
 * calls `showUpload`, and it comes back by itself after an unlock.
 */
export default function UploadBackupDialog({ service }: { service: ProjectService }) {
    const { upload, shown } = useBackupUpload();
    const close = () => showUpload(null);

    // The list has the new backup, whether or not the dialog is open.
    const isStored = upload?.phase === 'stored' && upload.service === service.uuid;
    useEffect(() => {
        if (isStored) reloadUnattended();
    }, [isStored]);

    // Another tab can lock full access before this page notices. Its next answer asks to unlock.
    const isLocked = upload?.phase === 'locked';
    useEffect(() => {
        if (isLocked) reloadUnattended();
    }, [isLocked]);

    return (
        <Dialog
            open={shown === service.uuid}
            onClose={close}
            title="Upload a backup"
            description={`Kept with the backups of ${service.name}. Nothing is restored yet.`}
        >
            {upload === null ? (
                <ChooseFile onChoose={(file) => void startUpload(service.uuid, file)} />
            ) : upload.service !== service.uuid ? (
                <p className="text-sm">
                    {upload.name} is on its way to another service. Upload this one when that has ended.
                </p>
            ) : (
                <UnderWay upload={upload} service={service} />
            )}
            <Actions upload={upload} isMine={upload?.service === service.uuid} onClose={close} />
        </Dialog>
    );
}

function ChooseFile({ onChoose }: { onChoose: (file: File) => void }) {
    const [over, setOver] = useState(false);

    return (
        <label
            data-over={over || undefined}
            className="flex min-h-28 cursor-pointer flex-col items-center justify-center gap-1 rounded-lg border border-dashed border-line-strong px-4 py-4 text-center text-sm has-focus-visible:ring-2 has-focus-visible:ring-focus hover:bg-hover data-over:border-accent-ink data-over:bg-hover"
            onDragOver={(event) => {
                event.preventDefault();
                setOver(true);
            }}
            onDragLeave={() => setOver(false)}
            onDrop={(event) => {
                event.preventDefault();
                setOver(false);
                const file = event.dataTransfer.files[0];
                if (file) onChoose(file);
            }}
        >
            <Icon name="upload" size={20} className="text-fg-subtle" />
            <span className="font-medium">Choose a backup</span>
            <span className="text-xs text-fg-muted">
                The .tar file that &quot;Download&quot; gives, from this hub or another
            </span>
            <input
                type="file"
                accept=".tar,application/x-tar"
                className="sr-only"
                onChange={(event) => {
                    const file = event.target.files?.[0];
                    if (file) onChoose(file);
                }}
            />
        </label>
    );
}

const words: Record<BackupUpload['phase'], string> = {
    sending: 'Sending it to the hub',
    locked: 'Paused, because full access has locked. Unlock the hub to go on.',
    waiting: 'The hub does not answer. It goes on as soon as it does.',
    checking: 'All of it is there. The hub reads it through, which takes a while for a large one.',
    stored: 'The hub has it and copies it to the storage. It stands in the list of backups, marked Uploaded.',
    failed: 'It was not uploaded.',
};

function UnderWay({ upload, service }: { upload: BackupUpload; service: ProjectService }) {
    const { phase, received, size, comparison } = upload;
    const percent = size > 0 ? Math.floor((received / size) * 100) : 0;
    const status = useRef<HTMLDivElement>(null);

    // What had the focus went away with the choice of a file.
    useEffect(() => status.current?.focus(), []);

    return (
        <div ref={status} tabIndex={-1} className="space-y-4 outline-none">
            <div className="space-y-2 text-sm">
                <div className="flex items-baseline gap-3">
                    <span className="min-w-0 flex-1 font-mono text-xs/5 wrap-anywhere">{upload.name}</span>
                    <span className="shrink-0 text-xs text-fg-muted tabular-nums">
                        {isUnderWay(upload) && phase !== 'checking' && `${percent}% of `}
                        {humanSize(size)}
                    </span>
                </div>
                {isUnderWay(upload) && (
                    <div
                        role="progressbar"
                        aria-label={`Upload of ${upload.name}`}
                        aria-valuenow={percent}
                        className="h-1.5 overflow-hidden rounded-full bg-surface-2"
                    >
                        <div
                            className="h-full origin-left rounded-full bg-accent transition-transform duration-(--motion-slow) motion-reduce:transition-none"
                            style={{ transform: `scaleX(${percent / 100})` }}
                        />
                    </div>
                )}
                <p role="status" className={phase === 'failed' ? 'text-danger' : 'text-fg-muted'}>
                    {words[phase]} {upload.error}
                </p>
            </div>
            {comparison && phase !== 'failed' && (
                <ComparisonNotice comparison={comparison}>
                    {comparison.level === 'major'
                        ? `This backup doesn't fit ${service.name}. It can be stored, and you are asked again before it is restored.`
                        : `It differs from ${service.name} as it is saved now. It can be stored all the same.`}
                </ComparisonNotice>
            )}
        </div>
    );
}

function Actions({ upload, isMine, onClose }: { upload: BackupUpload | null; isMine: boolean; onClose: () => void }) {
    const stop = async () => {
        const question = 'Stop the upload? What was sent so far is deleted from the hub.';
        if (await confirm(question, { action: 'Stop' })) stopUpload();
    };

    if (!isMine || !upload) {
        return (
            <div className="flex justify-end">
                <Button type="button" variant="ghost" onClick={onClose}>
                    {upload ? 'Close' : 'Cancel'}
                </Button>
            </div>
        );
    }

    return (
        <div className="flex flex-wrap justify-end gap-2">
            {isUnderWay(upload) ? (
                <>
                    {upload.phase !== 'checking' && (
                        <Button type="button" variant="ghost" onClick={() => void stop()}>
                            Stop the upload
                        </Button>
                    )}
                    <Button type="button" variant="ghost" onClick={onClose}>
                        Go on in the background
                    </Button>
                </>
            ) : (
                <>
                    {upload.phase === 'failed' && (
                        <Button type="button" variant="ghost" onClick={() => showUpload(upload.service)}>
                            Choose another file
                        </Button>
                    )}
                    <Button type="button" variant="ghost" onClick={onClose}>
                        Close
                    </Button>
                </>
            )}
        </div>
    );
}
