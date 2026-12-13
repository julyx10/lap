export const editableMetadataFields = [
  { key: 'e_title', group: 'organization', label: 'file_info.detail_fields.title' },
  { key: 'e_headline', group: 'organization', label: 'file_info.detail_fields.headline' },
  { key: 'comments', group: 'organization', label: 'file_info.comment' },
  { key: 'e_artist', group: 'organization', label: 'file_info.detail_fields.creator' },
  { key: 'e_copyright', group: 'organization', label: 'file_info.detail_fields.copyright' },
  { key: 'e_sublocation', group: 'location', label: 'file_info.detail_fields.sublocation' },
  { key: 'e_city', group: 'location', label: 'file_info.detail_fields.city' },
  { key: 'e_state', group: 'location', label: 'file_info.detail_fields.state' },
  { key: 'e_country', group: 'location', label: 'file_info.detail_fields.country' },
  { key: 'e_country_code', group: 'location', label: 'file_info.detail_fields.countryCode' },
] as const;

export type CameraSettingsBrand = 'fujifilm' | 'canon' | 'nikon' | 'sony' | 'panasonic' | 'olympus' | 'pentax';

const ALL_CAMERA_BRANDS: readonly CameraSettingsBrand[] = [
  'fujifilm', 'canon', 'nikon', 'sony', 'panasonic', 'olympus', 'pentax',
];

const cameraSettingsFieldDefs: ReadonlyArray<{ key: string; brands: readonly CameraSettingsBrand[] }> = [
  { key: 'filmSimulation', brands: ['fujifilm'] },
  { key: 'pictureStyle', brands: ['canon'] },
  { key: 'pictureControl', brands: ['nikon'] },
  { key: 'creativeStyle', brands: ['sony'] },
  { key: 'pictureProfile', brands: ['sony'] },
  { key: 'pictureEffect', brands: ['sony'] },
  { key: 'photoStyle', brands: ['panasonic'] },
  { key: 'pictureMode', brands: ['olympus'] },
  { key: 'artFilter', brands: ['olympus'] },
  { key: 'imageTone', brands: ['pentax'] },
  { key: 'dynamicRange', brands: ['fujifilm'] },
  { key: 'autoLightingOptimizer', brands: ['canon'] },
  { key: 'highlightTonePriority', brands: ['canon'] },
  { key: 'activeDLighting', brands: ['nikon'] },
  { key: 'dynamicRangeOptimizer', brands: ['sony'] },
  { key: 'intelligentDRange', brands: ['panasonic'] },
  { key: 'gradation', brands: ['olympus'] },
  { key: 'dynamicRangeExpansion', brands: ['pentax'] },
  { key: 'highlightCorrection', brands: ['pentax'] },
  { key: 'shadowCorrection', brands: ['pentax'] },
  { key: 'highlightTone', brands: ['fujifilm'] },
  { key: 'shadowTone', brands: ['fujifilm'] },
  { key: 'contrast', brands: ALL_CAMERA_BRANDS },
  { key: 'saturation', brands: ALL_CAMERA_BRANDS },
  { key: 'sharpness', brands: ALL_CAMERA_BRANDS },
  { key: 'noiseReduction', brands: ALL_CAMERA_BRANDS },
  { key: 'clarity', brands: ['fujifilm', 'nikon', 'pentax'] },
  { key: 'whiteBalanceShift', brands: ALL_CAMERA_BRANDS },
  { key: 'grainEffect', brands: ['fujifilm', 'olympus'] },
  { key: 'colorChromeEffect', brands: ['fujifilm'] },
  { key: 'colorChromeFxBlue', brands: ['fujifilm'] },
  { key: 'focusMode', brands: ALL_CAMERA_BRANDS },
  { key: 'driveMode', brands: ['fujifilm', 'canon', 'nikon', 'sony', 'olympus', 'pentax'] },
  { key: 'imageStabilization', brands: ALL_CAMERA_BRANDS },
  { key: 'shutterCount', brands: ['nikon', 'sony', 'pentax'] },
];

export function cameraSettingsFieldApplies(key: string, make: unknown, value: string): boolean {
  const name = String(make || '').toLowerCase();
  const aliases: Array<[RegExp, CameraSettingsBrand]> = [
    [/fuji/, 'fujifilm'], [/canon/, 'canon'], [/nikon/, 'nikon'], [/sony/, 'sony'],
    [/panasonic|leica/, 'panasonic'], [/olympus|om[ -]?system|om digital/, 'olympus'], [/pentax|ricoh/, 'pentax'],
  ];
  const brand = aliases.find(([pattern]) => pattern.test(name))?.[1];
  return brand
    ? !!cameraSettingsFieldDefs.find(field => field.key === key)?.brands.includes(brand)
    : value.trim() !== '';
}

export const cameraSettingsFields = [{
  key: 'cameraSettings.parameters', label: 'file_info.show_camera_parameters',
  sources: cameraSettingsFieldDefs.map(field => field.key),
}];
export function cameraSettingsSelectionKey(key: string): string {
  const source = key.replace(/^cameraSettings\./, '');
  return cameraSettingsFields.find(field => (field.sources as readonly string[]).includes(source))?.key || key;
}

// Field choices are independent of section expansion.
const fields = (section: string, keys: string[], details = false) => keys.map(key => ({
  key: `${section}.${key}`,
  label: `file_info.${details ? 'detail_fields.' : ''}${key}`,
}));
export const fileInfoFieldGroups = [
  { key: 'organization', label: 'file_info.organization', fields:
    editableMetadataFields
      .filter(field => field.group === 'organization')
      .map(field => ({ ...field, key: `organization.${field.key}` })),
  },
  { key: 'file', label: 'file_info.file', fields: [
    ...fields('file', ['name', 'folder', 'album_name', 'size', 'dimension']),
    ...fields('file', ['iccProfile', 'colorSpace', 'bitDepth'], true),
    ...fields('file', ['created_at', 'modified_at', 'last_scan_time']),
  ] },
  { key: 'capture', label: 'file_info.capture', fields: [
    ...fields('capture', ['taken_at', 'camera', 'lens', 'capture_settings']),
    ...fields('capture', ['flash', 'whiteBalance', 'exposureMode', 'exposureProgram', 'meteringMode', 'focalLength35mm', 'timeZone'], true),
  ] },
  { key: 'cameraSettings', label: 'file_info.camera_settings', fields: cameraSettingsFields },
  { key: 'location', label: 'file_info.geo_location', fields: [
    ...fields('location', ['geo_location']),
    { key: 'location.gps', label: 'GPS' },
    ...editableMetadataFields
      .filter(field => field.group === 'location')
      .map(field => ({ ...field, key: `location.${field.key}` })),
    ...fields('location', ['direction', 'directionRef'], true),
    { key: 'location.map', label: 'file_info.map' },
  ] },
  { key: 'source', label: 'file_info.source_metadata', fields: [
    ...fields('source', ['software', 'credit', 'source', 'usageTerms', 'rightsUrl'], true),
  ] },
];
export const allFileInfoFields = fileInfoFieldGroups.flatMap(group => group.fields.map(field => field.key));
export const defaultFileInfoFields = [
  'organization.e_title', 'organization.comments',
  'file.name', 'file.folder', 'file.size', 'file.dimension',
  'capture.taken_at', 'capture.camera', 'capture.lens', 'capture.capture_settings',
  'location.geo_location', 'location.map',
];
export function normalizeFileInfoFields(value: unknown): string[] {
  const selected = new Set(Array.isArray(value) ? value : defaultFileInfoFields);
  return allFileInfoFields.filter(key => selected.has(key));
}

export function getVisibleEditableMetadataFields(value: unknown) {
  const selected = new Set(normalizeFileInfoFields(value));
  return editableMetadataFields.filter(field => selected.has(`${field.group}.${field.key}`));
}
