export function validInvitation(value) {
    return /^LUM-[A-F0-9]{8}(-[A-F0-9]{8}){2}$/.test(value);
}
