import repository from "@/config/crSwitchRepository.txt?raw";

export const REPOSITORY_URL = repository.trim();
export const RELEASES_URL = `${REPOSITORY_URL}/releases`;
