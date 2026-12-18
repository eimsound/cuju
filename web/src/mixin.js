// Installs the methods of per-concern holder classes onto one runtime class prototype,
// preserving class-method property descriptors (non-enumerable, getters intact).

export function mixinMethods(target, ...holders) {
  for (const holder of holders) {
    const descriptors = Object.getOwnPropertyDescriptors(holder.prototype);
    delete descriptors.constructor;
    Object.defineProperties(target.prototype, descriptors);
  }
}
