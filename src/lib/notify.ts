import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface ApprovalTarget { workspace_id: string; approval_id: string }
export interface NotificationSettings { approve_from_notifications: boolean; native: boolean; buttons: boolean; platform: string }

export const getNotificationSettings = () => invoke<NotificationSettings>("get_notify_settings");
export const setNotificationSettings = (enabled: boolean) => invoke<NotificationSettings>("set_notify_settings", { approveFromNotifications: enabled });
export const listenOpenApproval = (handle: (target: ApprovalTarget) => void) =>
  listen<ApprovalTarget>("sf://open-approval", ({ payload }) => {
    if (typeof payload?.workspace_id === "string" && typeof payload.approval_id === "string") handle(payload);
  });
