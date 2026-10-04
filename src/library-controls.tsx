import { useEffect, useId, useState } from "react";
import { normalizeLibraryTags } from "./library-organization";
import type { LibraryEntryMetadata, LibrarySort } from "./library-organization";

export interface LibraryControlsProps {
  sort: LibrarySort;
  favoritesOnly: boolean;
  onSortChange: (sort: LibrarySort) => void;
  onFavoritesOnlyChange: (favoritesOnly: boolean) => void;
}

export function LibraryControls({
  sort, favoritesOnly, onSortChange, onFavoritesOnlyChange,
}: LibraryControlsProps) {
  const sortId = useId();
  return (
    <div className="library-controls">
      <div className="library-sort">
        <label htmlFor={sortId}>Sort library</label>
        <select id={sortId} value={sort} onChange={(event) => onSortChange(event.target.value as LibrarySort)}>
          <option value="name">Name</option>
          <option value="recent">Recently edited</option>
          <option value="steps">Most steps</option>
        </select>
      </div>
      <label className="check-row">
        <input type="checkbox" checked={favoritesOnly}
          onChange={(event) => onFavoritesOnlyChange(event.target.checked)} />
        Favorites only
      </label>
    </div>
  );
}

export interface LibraryMetadataEditorProps {
  entryKey: string;
  name: string;
  metadata: LibraryEntryMetadata;
  disabled?: boolean;
  onFavoriteChange: (favorite: boolean) => void;
  onTagsChange: (tags: string[]) => boolean | void;
}

export function LibraryMetadataEditor({
  entryKey, name, metadata, disabled = false, onFavoriteChange, onTagsChange,
}: LibraryMetadataEditorProps) {
  const helpId = useId();
  const errorId = useId();
  const savedTags = metadata.tags.join(", ");
  const [draftTags, setDraftTags] = useState(savedTags);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setDraftTags(savedTags);
    setError(null);
  }, [entryKey, savedTags]);
  const applyTags = () => {
    try {
      const tags = normalizeLibraryTags(draftTags.split(","));
      if (onTagsChange(tags) !== false) {
        setDraftTags(tags.join(", "));
        setError(null);
      }
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Tags could not be updated.");
    }
  };
  return (
    <fieldset className="library-metadata" disabled={disabled}>
      <legend>Library organization</legend>
      <button type="button" className="secondary-button" aria-pressed={metadata.favorite}
        aria-label={metadata.favorite ? `Remove ${name} from favorites` : `Add ${name} to favorites`}
        onClick={() => onFavoriteChange(!metadata.favorite)}>
        {metadata.favorite ? "★ Favorite" : "☆ Add favorite"}
      </button>
      <label>
        Tags
        <input value={draftTags} placeholder="Work, Games" aria-describedby={`${helpId}${error ? ` ${errorId}` : ""}`}
          aria-invalid={error !== null} onChange={(event) => { setDraftTags(event.target.value); setError(null); }}
          onKeyDown={(event) => {
            if (event.key === "Enter") { event.preventDefault(); applyTags(); }
            if (event.key === "Escape") { event.preventDefault(); setDraftTags(savedTags); setError(null); }
          }} />
      </label>
      <button type="button" className="secondary-button" disabled={draftTags === savedTags}
        onClick={applyTags}>Apply tags</button>
      <p id={helpId} className="field-help">Comma-separated tags. Favorites and tags stay on this device. Ordinary macro JSON omits organization; complete bundles can optionally include it.</p>
      {error && <p id={errorId} className="field-error" role="alert">{error}</p>}
    </fieldset>
  );
}
